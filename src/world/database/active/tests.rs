use super::super::tests::{Temp, state, terrain};
use super::*;
use crate::world::block::{AIR, GRASS, STONE};
use glam::Vec3;

pub(super) fn open(tmp: &Temp, empty: &[Region]) -> Result<ActiveWorld> {
    let mut s = Session::open(&tmp.0.join("world.sqlite"), Some(terrain()))?;
    let mut batch = vec![];
    for r in empty {
        for p in r.positions()? {
            batch.push(Voxels::empty(&s.header, p)?);
        }
    }
    if !batch.is_empty() {
        s.save_chunks(state(0.), &mut batch)?;
    }
    ActiveWorld::new(s)
}
pub(super) fn fail_writes(a: &ActiveWorld) -> Result<()> {
    a.session.db.execute_batch(
        "CREATE TEMP TRIGGER fail BEFORE UPDATE ON world BEGIN SELECT RAISE(ABORT,'fail'); END;",
    )?;
    Ok(())
}
fn ticks(a: &ActiveWorld) -> usize {
    let mut n = 0;
    a.tick(|_| n += 1);
    n
}
#[test]
fn overlapping_requests_share_generated_blocks_and_freeze_without_catchup() -> Result<()> {
    let tmp = Temp::new();
    let mut a = open(&tmp, &[])?;
    let player = Region::around_player([-1, 0], 0);
    let extra = Region {
        center: ChunkPos::new(-1, 0),
        radius: 0,
    };
    assert_eq!(a.reconcile(&[player, extra], state(1.))?, (0, 1));
    assert_eq!(ticks(&a), 1);
    assert_eq!(a.reconcile(&[extra], state(2.))?, (0, 0));
    assert_eq!(ticks(&a), 1);
    let p = extra.center;
    let expected = a.world.terrain.generate_chunk(p);
    let chunk = a.world.chunk(p).unwrap();
    for y in 0..1024 {
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(chunk.surface().get(x, y, z), expected.get(x, y, z));
            }
        }
    }
    let revision = a.resident[&p].revision;
    a.reconcile(&[], state(3.))?;
    assert_eq!(ticks(&a), 0);
    assert_eq!(a.block([-1, 0, 0]), None);
    assert_eq!(
        (
            a.world.loaded_count(),
            a.world.full_count(),
            a.world.memory_bytes()
        ),
        (0, 0, 0)
    );
    assert_eq!(a.reconcile(&[player], state(900.))?, (1, 0));
    assert_eq!(a.resident[&p].revision, revision);
    assert_eq!(ticks(&a), 1);
    assert!(a.session.load(ChunkPos::new(0, 0))?.is_none());
    Ok(())
}
#[test]
fn live_and_reloaded_blocks_agree_with_collision_occlusion_and_mesh() -> Result<()> {
    let tmp = Temp::new();
    let area = [Region::around_player([0, 0], 1)];
    let p = area[0].center;
    let mut a = open(&tmp, &area)?;
    let faces = |a: &ActiveWorld| {
        mesher::build_mesh(&a.world, p, false, [0; 3], 1)
            .unwrap()
            .faces
    };
    let hit = |a: &ActiveWorld| a.occupied(Vec3::new(0.5, 15., 2.5), 1.8).unwrap();
    let blocked = |a: &ActiveWorld| {
        a.world
            .ray_occluded([-3., 15.5, 2.5], Vec3::new(3., 15.5, 2.5))
    };
    assert_eq!(a.reconcile(&area, state(1.))?, (9, 0));
    assert_eq!(faces(&a), 0);
    a.edit(&[([0, 15, 2], STONE), ([0, 16, 2], GRASS)])?;
    assert_eq!(faces(&a), 10);
    let (stamp, old) = a.snapshot(p, [0; 3]).unwrap();
    a.edit(&[([-1, 15, 2], STONE)])?;
    assert_ne!(a.mesh_stamp(p), Some(stamp));
    let late = mesher::build_snapshot(&old, false);
    assert_eq!(late.faces, 10);
    assert!(a.accept_mesh(p, stamp, late).is_none());
    for _ in 0..2 {
        assert!(hit(&a) && blocked(&a));
        assert_eq!(a.world.ground_height_at(0.5, 2.5), Some(17.));
        let c = a.world.chunk(p).unwrap();
        assert!(c.is_opaque(0, 15, 2));
        assert_eq!(c.surface().get(0, 15, 2), STONE);
        assert_eq!(a.block([0, 15, 2]), Some(STONE));
        assert_eq!(faces(&a), 9);
        let (stamp, snapshot) = a.snapshot(p, [0; 3]).unwrap();
        assert_eq!(
            a.accept_mesh(p, stamp, mesher::build_snapshot(&snapshot, false))
                .unwrap()
                .faces,
            9
        );
        a.reconcile(&[], state(2.))?;
        assert!(a.snapshot(p, [0; 3]).is_none());
        assert_eq!(a.reconcile(&area, state(3.))?, (9, 0));
        assert_ne!(a.mesh_stamp(p), Some(stamp));
    }
    a.edit(&[([0, 15, 2], GRASS)])?;
    assert_eq!(a.world.ground_height_at(0.5, 2.5), Some(17.));
    a.edit(&[([0, 15, 2], AIR), ([0, 16, 2], AIR), ([-1, 15, 2], AIR)])?;
    assert_eq!(a.world.chunk(p).unwrap().sections().occupied_count(), 0);
    a.reconcile(&[], state(4.))?;
    assert_eq!(a.reconcile(&area, state(5.))?, (9, 0));
    assert_eq!(faces(&a), 0);
    assert!(!hit(&a) && !blocked(&a));
    Ok(())
}
#[test]
fn failed_departure_freezes_but_preserves_the_only_dirty_copy() -> Result<()> {
    let tmp = Temp::new();
    let area = [
        Region::around_player([-1, 0], 0),
        Region::around_player([0, 0], 0),
    ];
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(1.))?;
    let left = [-1, 15, 2];
    let right = [0, 15, 2];
    for invalid in [[16, 15, 2], [0, 1024, 2]] {
        assert!(a.edit(&[(left, STONE), (invalid, STONE)]).is_err());
        assert_eq!(a.block(left), Some(AIR));
    }
    a.edit(&[(left, STONE), (right, STONE)])?;
    fail_writes(&a)?;
    assert!(a.reconcile(&area[1..], state(2.)).is_err());
    assert_eq!(ticks(&a), 1);
    assert_eq!(a.block(left), None);
    assert_eq!(a.occupied(Vec3::new(0., 15., 2.5), 1.8), None);
    assert_eq!(a.occupied(Vec3::new(0.5, 15., 2.5), 1.8), Some(true));
    assert_eq!(a.world.loaded_count(), 2);
    assert_eq!(a.reconcile(&area, state(3.))?, (0, 0));
    for (r, point) in area.iter().zip([left, right]) {
        assert_eq!(a.block(point), Some(STONE));
        assert_eq!(a.session.load(r.center)?.unwrap().get(point)?, AIR);
    }
    a.session.db.execute_batch("DROP TRIGGER fail")?;
    a.save(state(4.))?;
    drop(a);
    let mut a = ActiveWorld::new(Session::open(&tmp.0.join("world.sqlite"), None)?)?;
    assert_eq!(a.session.header.progress, state(4.));
    assert_eq!(a.reconcile(&area, state(5.))?, (2, 0));
    for point in [left, right] {
        assert_eq!(a.block(point), Some(STONE));
    }
    Ok(())
}
#[test]
fn first_generation_commits_with_pending_edits_and_corruption_stops_publication() -> Result<()> {
    let tmp = Temp::new();
    let area = [
        Region::around_player([-1, 0], 0),
        Region::around_player([0, 0], 0),
    ];
    let mut a = open(&tmp, &area[..1])?;
    a.reconcile(&area[..1], state(1.))?;
    a.edit(&[([-1, 15, 2], STONE)])?;
    fail_writes(&a)?;
    assert!(a.reconcile(&area, state(2.)).is_err());
    assert_eq!(a.world.loaded_count(), 1);
    assert_eq!(a.session.header.progress, state(0.));
    assert!(a.session.load(area[1].center)?.is_none());
    assert_eq!(
        a.session.load(area[0].center)?.unwrap().get([-1, 15, 2])?,
        AIR
    );
    a.session.db.execute_batch("DROP TRIGGER fail")?;
    assert_eq!(a.reconcile(&area, state(3.))?, (0, 1));
    for r in area {
        assert_eq!(a.resident[&r.center].revision, a.session.header.revision);
    }
    a.reconcile(&[], state(4.))?;
    a.session
        .db
        .execute_batch("UPDATE sections SET payload=x'00' WHERE sy=0")?;
    assert!(a.reconcile(&area, state(5.)).is_err());
    assert_eq!(a.world.loaded_count(), 0);
    assert_eq!(ticks(&a), 0);
    Ok(())
}

#[test]
fn plants_occupy_voxels_without_cube_faces_or_collision() -> Result<()> {
    use crate::world::block::{LAVENDER, SHORT_GRASS};
    let tmp = Temp::new();
    let area = [Region::around_player([0, 0], 1)];
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(1.))?;
    let pos = area[0].center;
    let faces = |a: &ActiveWorld| {
        mesher::build_mesh(&a.world, pos, false, [0; 3], 1)
            .unwrap()
            .faces
    };
    a.edit(&[([2, 15, 2], GRASS), ([3, 15, 2], GRASS)])?;
    let ground_faces = faces(&a);
    a.edit(&[([2, 16, 2], LAVENDER), ([3, 16, 2], SHORT_GRASS)])?;
    assert_eq!(a.occupied(Vec3::new(2.5, 16., 2.5), 1.8), Some(false));
    assert!(
        !a.world
            .ray_occluded([1., 16.5, 2.5], Vec3::new(5., 16.5, 2.5))
    );
    assert_eq!(faces(&a), ground_faces);
    assert_eq!(a.block([2, 16, 2]), Some(LAVENDER));
    a.edit(&[([2, 16, 2], STONE)])?;
    assert_eq!(a.occupied(Vec3::new(2.5, 16., 2.5), 1.8), Some(true));
    a.edit(&[([2, 16, 2], AIR)])?;
    a.reconcile(&[], state(2.))?;
    a.reconcile(&area, state(3.))?;
    assert_eq!(a.block([2, 16, 2]), Some(AIR));
    assert_eq!(a.block([3, 16, 2]), Some(SHORT_GRASS));
    assert_eq!(
        a.world
            .chunk(pos)
            .unwrap()
            .surface()
            .plants()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(faces(&a), ground_faces);
    a.edit(&[([3, 15, 2], AIR)])?;
    a.reconcile(&[], state(4.))?;
    a.reconcile(&area, state(5.))?;
    assert_eq!(a.block([3, 16, 2]), Some(AIR));
    Ok(())
}

#[test]
fn transparent_cubes_block_movement_and_support_plants_across_reload() -> Result<()> {
    use crate::world::block::{GLASS, ICE, LAVENDER, OAK_LEAVES, WATER};
    let tmp = Temp::new();
    let area = [Region::around_player([0, 0], 0)];
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(1.))?;
    let point = [4, 15, 4];
    let above = [4, 16, 4];
    a.edit(&[(point, STONE), (above, LAVENDER)])?;
    for id in [GLASS, ICE, OAK_LEAVES] {
        a.edit(&[(point, id)])?;
        assert_eq!(a.block(above), Some(LAVENDER));
        assert_eq!(a.occupied(Vec3::new(4.5, 15., 4.5), 1.8), Some(true));
        assert_eq!(a.occupied(Vec3::new(4.5, 16., 4.5), 1.8), Some(false));
        assert!(!a.world.ray_occluded([1., 15.5, 4.5], Vec3::new(8., 15.5, 4.5)));
    }
    a.reconcile(&[], state(2.))?;
    a.reconcile(&area, state(3.))?;
    assert_eq!(a.occupied(Vec3::new(4.5, 15., 4.5), 1.8), Some(true));
    a.edit(&[(point, WATER)])?;
    assert_eq!(a.block(above), Some(AIR));
    assert_eq!(a.occupied(Vec3::new(4.5, 15., 4.5), 1.8), Some(false));
    Ok(())
}
