use super::super::{
    Region,
    tests::{fail_writes, open},
};
use super::*;
use crate::world::{
    block::{self, AIR, GRASS, STONE, WATER},
    database::{
        Session,
        tests::{Temp, state},
    },
};
mod lossy;

fn region(x: i32, z: i32) -> Region {
    Region {
        center: ChunkPos::new(x, z),
        radius: 0,
    }
}
fn reopen(tmp: &Temp) -> Result<ActiveWorld> {
    ActiveWorld::new(Session::open(&tmp.0.join("world.sqlite"), None)?)
}
fn levels(a: &mut ActiveWorld) -> Vec<u32> {
    std::mem::take(&mut a.lod.builds)
        .into_iter()
        .map(|k| k.depth + 2)
        .collect()
}

#[test]
fn distance_requests_rebuild_only_changed_branch_and_survive_restart() -> Result<()> {
    let tmp = Temp::new();
    let area = [
        region(-1, -1),
        region(-2, -1),
        region(-3, -2),
        region(-7, -7),
    ];
    let p = area[0].center;
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(1.))?;
    a.edit(&[([-1, 15, -1], STONE), ([-17, 20, -1], GRASS)])?;
    a.save(state(2.))?;
    assert_eq!(a.real_mesh(p, 5)?.unwrap().len(), 12);
    assert_eq!(levels(&mut a).len(), 10);
    for id in [GRASS, AIR, WATER] {
        a.edit(&[([-1, 15, -1], id)])?;
    }
    a.reconcile(&[], state(3.))?;
    assert!(a.lod.builds.is_empty());
    for (target, expected) in [
        (2, vec![2]),
        (2, vec![]),
        (3, vec![3]),
        (4, vec![4]),
        (5, vec![5]),
        (5, vec![]),
    ] {
        let mesh = a.real_mesh(p, target)?.unwrap();
        assert_eq!(mesh.iter().filter(|q| q.id == WATER).count(), 6);
        assert_eq!(levels(&mut a), expected);
    }
    assert_eq!(a.lod.reads, 1);
    a.reconcile(&area[..1], state(4.))?;
    a.edit(&[([-1, 15, -1], AIR)])?;
    a.reconcile(&[], state(5.))?;
    let expected = a.real_mesh(p, 5)?.unwrap();
    assert_eq!(levels(&mut a), [2, 3, 4, 5]);
    assert_eq!(expected.len(), 6);
    assert!(expected.iter().all(|q| q.id == GRASS));
    assert_eq!(a.lod.reads, 2);
    drop(a);
    let mut a = reopen(&tmp)?;
    a.save(state(100.))?;
    assert_eq!(a.real_mesh(p, 5)?.unwrap(), expected);
    assert_eq!((a.lod.reads, a.lod.probes, a.lod.errors), (0, 1, 0));
    assert!(a.lod.builds.is_empty());
    assert_eq!(a.world.loaded_count(), 0);
    Ok(())
}

#[test]
fn pending_mesh_is_promoted_only_after_success_and_rejects_later_changes() -> Result<()> {
    let tmp = Temp::new();
    let area = [region(0, 0)];
    let p = area[0].center;
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(0.))?;
    assert!(a.real_mesh(p, 3)?.unwrap().is_empty());
    let old = a.source(Node::new(p, 3)?)?.unwrap();
    a.edit(&[([0, 0, 0], STONE)])?;
    let stone = a.real_mesh(p, 3)?.unwrap();
    assert_eq!(stone.len(), 6);
    fail_writes(&a)?;
    assert!(a.reconcile(&[], state(1.)).is_err());
    levels(&mut a);
    assert_eq!(a.real_mesh(p, 3)?.unwrap(), stone);
    assert!(a.lod.builds.is_empty());
    assert!(
        store::get(a.lod.db.as_ref().unwrap(), Node::new(p, 3)?, old, 1024)?
            .unwrap()
            .is_empty()
    );
    a.session.db.execute_batch("DROP TRIGGER fail")?;
    a.reconcile(&[], state(2.))?;
    assert_eq!(a.real_mesh(p, 3)?.unwrap(), stone);
    assert!(a.lod.builds.is_empty());
    a.reconcile(&area, state(3.))?;
    a.edit(&[([0, 0, 0], GRASS)])?;
    a.real_mesh(p, 3)?;
    a.edit(&[([0, 0, 0], AIR)])?;
    a.save(state(4.))?;
    assert!(a.real_mesh(p, 3)?.unwrap().is_empty());
    Ok(())
}

#[test]
fn sparse_tower_and_known_air_exclude_procedural_samples_without_activation() -> Result<()> {
    let tmp = Temp::new();
    let area = [region(1, 1), region(2, 1)];
    let p = area[0].center;
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(0.))?;
    let tower: Vec<_> = (0..500).map(|y| ([19, y, 19], STONE)).collect();
    a.edit(&tower)?;
    a.reconcile(&[], state(1.))?;
    let mesh = a.real_mesh(p, 10)?.unwrap();
    assert!(mesh.iter().any(|q| q.face == 2 && q.lo == [19, 500, 19]));
    assert_eq!(a.lod.reads, 2);
    assert_eq!(a.world.loaded_count(), 0);
    assert!(a.procedural_column(19, 19, 10)?.is_none());
    assert!(a.procedural_column(32, 19, 10)?.is_none());
    assert!(a.procedural_column(48, 19, 10)?.is_some());
    let q = ChunkPos::new(-1, 0);
    let probes = a.lod.probes;
    assert_eq!(a.real_mesh(q, 10)?, None);
    assert_eq!(a.lod.probes, probes + 1);
    assert!(a.session.load(ChunkPos::new(3, 1))?.is_none());
    assert!(a.real_mesh(p, 11).is_err());
    Ok(())
}

#[test]
fn adjacent_chunks_merge_rectangles_and_preserve_partially_exposed_materials() -> Result<()> {
    let tmp = Temp::new();
    let area = [region(0, 0), region(1, 0), region(0, 1), region(1, 1)];
    let mut a = open(&tmp, &area)?;
    a.reconcile(&area, state(0.))?;
    let p = area[0].center;
    let floor: Vec<_> = (0..32)
        .flat_map(|x| (0..32).map(move |z| ([x, 15, z], STONE)))
        .collect();
    a.edit(&floor)?;
    let mesh = a.real_mesh(p, 3)?.unwrap();
    assert_eq!(mesh.len(), 6);
    assert!(
        mesh.iter()
            .any(|q| q.face == 2 && q.lo == [0, 16, 0] && q.hi == [32, 16, 32])
    );
    let mut edits = vec![];
    for x in 14..18 {
        for z in 14..18 {
            for y in 16..23 {
                let id = [STONE, GRASS, WATER, AIR][((x * 23 + y * 7 + z * 13) % 4) as usize];
                edits.push(([x, y, z], id));
            }
        }
    }
    a.edit(&edits)?;
    let mesh = a.real_mesh(p, 3)?.unwrap();
    let mut actual = std::collections::BTreeSet::new();
    for q in mesh {
        let n = usize::from(q.face / 2);
        let u = (n + 1) % 3;
        let v = (n + 2) % 3;
        for i in q.lo[u]..q.hi[u] {
            for j in q.lo[v]..q.hi[v] {
                let mut point = q.lo;
                point[u] = i;
                point[v] = j;
                if q.face % 2 == 0 {
                    point[n] -= 1;
                }
                assert!(actual.insert((point, q.face, q.id)));
            }
        }
    }
    for x in 0..32 {
        for z in 0..32 {
            for y in 15..23 {
                let id = a.world.block_at(x, y, z);
                if id == AIR {
                    continue;
                }
                for face in 0..6u8 {
                    let mut other = [x, y, z];
                    other[usize::from(face / 2)] += if face % 2 == 0 { 1 } else { -1 };
                    let neighbor = a.world.block_at(other[0], other[1], other[2]);
                    if neighbor != id && !block::info(neighbor).is_opaque {
                        assert!(actual.remove(&([x as u16, y as u16, z as u16], face, id)));
                    }
                }
            }
        }
    }
    assert!(actual.is_empty());
    Ok(())
}

#[test]
fn cache_corruption_write_failure_and_restore_leave_authority_with_world() -> Result<()> {
    let tmp = Temp::new();
    let area = [region(0, 0)];
    let p = area[0].center;
    let mut a = open(&tmp, &area)?;
    let backup = tmp.0.join("original.sqlite");
    a.session.backup(&backup)?;
    a.reconcile(&area, state(0.))?;
    a.edit(&[([3, 25, 4], STONE)])?;
    a.reconcile(&[], state(1.))?;
    let expected = a.real_mesh(p, 4)?.unwrap();
    assert_eq!(expected.len(), 6);
    levels(&mut a);
    a.lod
        .db
        .as_ref()
        .unwrap()
        .execute_batch("UPDATE lod_quads SET payload=x'00' WHERE depth=2")?;
    assert_eq!(a.real_mesh(p, 4)?.unwrap(), expected);
    assert_eq!(levels(&mut a), [4]);
    assert_eq!(a.lod.reads, 1);
    a.lod.db.as_ref().unwrap().execute_batch(
        "DELETE FROM lod_quads;
        CREATE TEMP TRIGGER fail BEFORE INSERT ON lod_quads BEGIN SELECT RAISE(ABORT,'fail'); END;",
    )?;
    assert_eq!(a.real_mesh(p, 4)?.unwrap(), expected);
    assert_eq!(a.lod.errors, 3);
    assert_eq!(a.lod.reads, 2);
    assert_eq!(a.world.loaded_count(), 0);
    a.lod
        .db
        .as_ref()
        .unwrap()
        .execute_batch("DROP TRIGGER fail")?;
    a.real_mesh(p, 4)?;
    a.session.restore(&backup, &tmp.0.join("before.sqlite"))?;
    drop(a);
    let mut a = reopen(&tmp)?;
    assert!(a.real_mesh(p, 4)?.unwrap().is_empty());
    assert_eq!(levels(&mut a), [2, 3, 4]);
    Ok(())
}

#[test]
fn new_sibling_prevents_promotion_of_a_partial_parent() -> Result<()> {
    let tmp = Temp::new();
    let area = [region(0, 0), region(1, 0)];
    let p = area[0].center;
    let mut a = open(&tmp, &area[..1])?;
    a.reconcile(&area[..1], state(0.))?;
    a.edit(&[([0, 900, 0], STONE)])?;
    assert_eq!(a.real_mesh(p, 3)?.unwrap().len(), 6);
    levels(&mut a);
    a.reconcile(&area, state(1.))?;
    let full = a.real_mesh(p, 3)?.unwrap();
    assert!(full.iter().any(|q| q.hi[0] > 16));
    assert_eq!(levels(&mut a), [2, 3]);
    let expected = full.clone();
    a.reconcile(&[], state(2.))?;
    a.lod
        .db
        .as_ref()
        .unwrap()
        .execute_batch("DELETE FROM lod_quads")?;
    assert_eq!(a.real_mesh(p, 3)?.unwrap(), expected);
    assert_eq!(a.lod.reads, 2);
    assert_eq!(a.world.loaded_count(), 0);
    Ok(())
}

#[test]
fn real_terrain_reports_per_level_cost_and_reuses_cached_parent() -> Result<()> {
    let tmp = Temp::new();
    let mut a = open(&tmp, &[])?;
    let area: Vec<_> = (-4..0)
        .flat_map(|x| (0..4).map(move |z| region(x, z)))
        .collect();
    assert_eq!(a.reconcile(&area, state(0.))?, (0, 16));
    a.reconcile(&[], state(1.))?;
    let p = area[0].center;
    let mesh = a.real_mesh(p, 4)?.unwrap();
    assert_eq!(a.lod.reads, 16);
    assert_eq!(a.lod.errors, 0);
    assert_eq!(levels(&mut a).len(), 21);
    let db = a.lod.db.as_ref().unwrap();
    for depth in 0..3 {
        let mut query = db.prepare("SELECT payload FROM lod_quads WHERE depth=?")?;
        let mut rows = query.query([depth])?;
        let (mut count, mut quads, mut bytes, mut peak) = (0, 0, 0, 0);
        while let Some(row) = rows.next()? {
            let data = row.get_ref(0)?.as_blob()?;
            count += 1;
            bytes += data.len();
            peak = peak.max(data.len());
            quads += store::decode(data, 16 << depth, 1024)?.len();
        }
        assert_eq!(count, 16 >> (2 * depth));
        eprintln!(
            "LOD {}: {count} nodes, {quads} quads, {bytes} bytes, largest {peak} bytes",
            depth + 2
        );
    }
    assert_eq!(a.real_mesh(p, 4)?.unwrap(), mesh);
    assert!(a.lod.builds.is_empty());
    assert_eq!(a.world.loaded_count(), 0);
    Ok(())
}
