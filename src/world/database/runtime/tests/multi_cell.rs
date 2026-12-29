use super::*;
use crate::{
    creative::{Action, Inventory},
    player::{Movement, occupied},
    world::{
        block::StateId,
        mesher::{YRange, build_loaded_mesh_range},
    },
};
use glam::{Quat, Vec3};

const CENTER: ChunkPos = ChunkPos::new(0, 0);
const WEST: ChunkPos = ChunkPos::new(-1, 0);
const NORTH: ChunkPos = ChunkPos::new(0, -1);
const FAR: ChunkPos = ChunkPos::new(80, 80);

fn flat(dir: &Temp) -> Result<World> {
    Ok(World::open_saved(
        &dir.0,
        TerrainConfig::from_seed(42).with_height(512),
        MapKind::Superflat,
    )?
    .0)
}

fn sql(world: &World, statement: &str) -> Result<()> {
    let db = world.database.as_ref().unwrap().storage.lock().unwrap();
    db.session.db.execute_batch(statement)?;
    Ok(())
}

#[test]
#[ignore = "run alone with MC_RESOURCE_PACK pointing to a published Blender project"]
fn published_pack_preserves_block_interactions() -> Result<()> {
    let path = crate::config::resource_pack().ok_or("请用 MC_RESOURCE_PACK 指定发布的 v2 包")?;
    let (pack, _) = crate::assets::pack::PackSet::open(std::slice::from_ref(&path), true)?;
    for block in ["door", "bench", "torch"] {
        let model = format!("models/blocks/{block}.glb");
        if !pack.contains(&model) {
            return Err(format!("{} 缺少 {model}，不能用内置模型代替验收", path.display()).into());
        }
    }
    // Install before the first state lookup: the process-wide catalog cannot be replaced.
    crate::assets::prepare_roots(vec![path.clone()], Some(&path))?;
    door_spans_two_sections_with_one_mesh_and_one_saved_switch()?;
    bench_crosses_negative_chunk_edges_atomically_and_reopens_from_either_end()?;
    dormant_wall_attachments_are_rechecked_when_either_side_returns()
}

#[test]
fn door_spans_two_sections_with_one_mesh_and_one_saved_switch() -> Result<()> {
    let dir = Temp::new();
    let mut world = flat(&dir)?;
    advance(&mut world, CENTER);
    let closed = StateId::from_command("door").unwrap();
    let root = [2, 15, 2];
    let upper = [2, 16, 2];
    let mut inventory = Inventory::default();
    for id in [block::DOOR, block::BENCH] {
        assert_eq!(
            inventory.catalog.iter().filter(|s| s.block() == id).count(),
            1
        );
    }
    inventory.slots[0] = closed;
    world.set_block([2, 14, 2], block::STONE)?;
    let above = Vec3::new(2.5, 19., 2.5);
    let place = |inv: &mut Inventory, world: &mut World| {
        inv.interact(world, &Movement::Free, above, Vec3::NEG_Y, Action::Place)
    };
    world.set_block(upper, block::STONE)?;
    // Aim under the obstructing block, at the top face of the support.
    let low_eye = Vec3::new(2.5, 15.75, 0.5);
    let low_ray = Vec3::new(0., -0.75, 2.);
    assert_eq!(
        world.target(low_eye, low_ray, false).unwrap().cell,
        [2, 14, 2]
    );
    assert!(!inventory.interact(&mut world, &Movement::Free, low_eye, low_ray, Action::Place)?);
    assert_eq!(world.block_at(2, 15, 2), block::AIR);
    world.set_block(upper, block::AIR)?;
    assert!(place(&mut inventory, &mut world)?);
    assert_eq!(world.state_at(2, 16, 2), Some(closed.members()[0].1));
    let front = Vec3::new(2.5, 16.5, 0.5);
    let side = Vec3::new(0.5, 16.5, 2.5);
    assert_eq!(world.target(front, Vec3::Z, false).unwrap().cell, upper);
    assert_eq!(world.pick(front, Vec3::Z), Some((root, closed)));
    assert_eq!(world.pick(front - Vec3::Y, Vec3::Z), Some((root, closed)));
    let straight = Vec3::new(2.5, 16.2, 2.1);
    let turned = Vec3::new(2.1, 16.2, 2.5);
    assert!(occupied(&world, straight, 0.6));
    assert!(!occupied(&world, turned, 0.6));
    let mesh = build_loaded_mesh_range(
        &world,
        CENTER,
        true,
        [0; 3],
        1,
        YRange::new(15, 17).unwrap(),
    )
    .unwrap();
    let block::Geometry::Mesh(nodes) = &closed.resolve().model.geometry else {
        panic!()
    };
    assert_eq!(
        mesh.vertices.iter().filter(|v| v.is_model_corner()).count(),
        nodes[0].triangles.len() * 3
    );
    assert_eq!(mesh.section_counts[1], 0);
    world.pose_node(upper, "panel", Quat::IDENTITY, Vec3::ZERO, Some(0.4))?;
    assert!(world.controls.nodes.contains_key(&(root, closed, 0)));
    inventory.selected = 1;
    assert!(inventory.interact(&mut world, &Movement::Free, front, Vec3::Z, Action::Pick)?);
    assert_eq!(inventory.held(), closed);
    assert!(inventory.interact(&mut world, &Movement::Free, front, Vec3::Z, Action::Place)?);
    assert!(world.controls.nodes.is_empty());
    assert_eq!(world.pick(front, Vec3::Z), None);
    assert!(!occupied(&world, straight, 0.6));
    assert!(occupied(&world, turned, 0.6));
    assert!(world.set_state([2, 511, 2], closed).is_err());
    assert_eq!(world.state_at(2, 511, 2), Some(StateId::AIR));
    drop(world);
    let mut world = flat(&dir)?;
    advance(&mut world, CENTER);
    assert_eq!(
        world.pick(side, Vec3::X),
        Some((root, closed.toggled().unwrap()))
    );
    assert!(occupied(&world, turned, 0.6));
    assert!(inventory.interact(&mut world, &Movement::Free, side, Vec3::X, Action::Remove)?);
    assert_eq!(world.block_at(2, 15, 2), block::AIR);
    assert_eq!(world.block_at(2, 16, 2), block::AIR);
    world.set_state(root, closed)?;
    world.set_block([2, 14, 2], block::AIR)?;
    assert_eq!(world.block_at(2, 15, 2), block::AIR);
    assert_eq!(world.block_at(2, 16, 2), block::AIR);
    Ok(())
}

#[test]
fn bench_crosses_negative_chunk_edges_atomically_and_reopens_from_either_end() -> Result<()> {
    let dir = Temp::new();
    let mut world = flat(&dir)?;
    let root = [-1, 31, 3];
    let member = [0, 31, 3];
    let bench = StateId::from_command("bench").unwrap();
    world.set_active_chunks([WEST]);
    advance(&mut world, FAR);
    assert!(world.set_state(root, bench).is_err());
    assert_eq!(world.state_at(-1, 31, 3), Some(StateId::AIR));
    world.set_active_chunks([WEST, CENTER, NORTH]);
    advance(&mut world, FAR);
    world.edited.clear();
    // Fail the second section write, after the first chunk has been modified in the transaction.
    sql(
        &world,
        "CREATE TEMP TRIGGER stop_member BEFORE INSERT ON sections
        WHEN NEW.cx=0 AND NEW.cz=0 AND NEW.sy=1 BEGIN SELECT RAISE(ABORT,'member write'); END;",
    )?;
    assert!(
        world
            .set_state(root, bench)
            .unwrap_err()
            .to_string()
            .contains("member write")
    );
    assert!(world.edited.is_empty());
    for [x, y, z] in [root, member] {
        assert_eq!(world.state_at(x, y, z), Some(StateId::AIR));
        let db = world.database.as_ref().unwrap().storage.lock().unwrap();
        assert_eq!(
            db.session
                .load(ChunkPos::from_block(x, z))?
                .unwrap()
                .state([x, y, z])?,
            StateId::AIR
        );
    }
    sql(&world, "DROP TRIGGER stop_member;")?;
    assert!(world.set_state(root, bench)?);
    let east = bench.with_facing(block::Facing::East).unwrap();
    assert!(world.set_state([4, 31, -1], east)?);
    drop(world);
    let mut world = flat(&dir)?;
    world.set_active_chunks([CENTER]);
    advance(&mut world, FAR);
    assert!(world.object_at(member).is_none());
    assert!(world.set_block(member, block::AIR).is_err());
    assert!(world.chunk(WEST).is_none());
    world.set_active_chunks([CENTER, WEST, NORTH]);
    advance(&mut world, FAR);
    assert_eq!(world.object_at(member).unwrap().root, root);
    assert_eq!(world.object_at([4, 31, 0]).unwrap().state, east);
    let eye = Vec3::new(0.5, 33., 3.5);
    assert_eq!(world.pick(eye, Vec3::NEG_Y), Some((root, bench)));
    let hit = world.target(eye, Vec3::NEG_Y, false).unwrap();
    assert_eq!(hit.cell, member);
    // Starting between the legs, the ray must enter the second cell before hitting its leg.
    let leg = world
        .target(Vec3::new(-0.45, 31.2, 3.5), Vec3::X, false)
        .unwrap();
    assert_eq!((leg.cell, leg.object.root), (member, root));
    let mut inventory = Inventory::default();
    let front = Vec3::new(0.5, 31.43, 1.5);
    assert!(inventory.interact(&mut world, &Movement::Free, front, Vec3::Z, Action::Place)?);
    assert_eq!(world.block_at(0, 31, 2), block::STONE);
    assert_eq!(world.block_at(-1, 31, 2), block::AIR);
    assert!(occupied(&world, Vec3::new(0.5, 31.4, 3.35), 0.5));
    assert!(!occupied(&world, Vec3::new(0.5, 31.5, 3.35), 0.5));
    assert!(occupied(&world, Vec3::new(0.5, 31.5, 3.75), 0.5));
    assert!(world.set_block(member, block::STONE)?);
    assert!(world.set_block([4, 31, -1], block::AIR)?);
    drop(world);
    let mut world = flat(&dir)?;
    world.set_active_chunks([CENTER, WEST, NORTH]);
    advance(&mut world, FAR);
    assert_eq!(world.block_at(0, 31, 3), block::STONE);
    for [x, y, z] in [root, [4, 31, -1], [4, 31, 0]] {
        assert_eq!(world.state_at(x, y, z), Some(StateId::AIR));
    }
    Ok(())
}

#[test]
fn dormant_wall_attachments_are_rechecked_when_either_side_returns() -> Result<()> {
    for returning in [WEST, CENTER] {
        let dir = Temp::new();
        let mut world = flat(&dir)?;
        let torch = StateId::from_key("torch[lit=false,mount=west]").unwrap();
        world.set_active_chunks([WEST, CENTER]);
        advance(&mut world, FAR);
        for z in [2, 3] {
            world.set_block([-1, 15, z], block::STONE)?;
            world.set_state([0, 15, z], torch)?;
        }
        world.set_active_chunks([WEST]);
        advance(&mut world, FAR);
        assert!(world.chunk(CENTER).is_none());
        assert!(world.set_block([-1, 15, 2], block::AIR)?);
        assert!(world.chunk(CENTER).is_none());
        drop(world);
        let mut world = flat(&dir)?;
        world.set_active_chunks([if returning == WEST { CENTER } else { WEST }]);
        advance(&mut world, FAR);
        if returning == WEST {
            assert_eq!(world.state_at(0, 15, 2), Some(torch));
        }
        world.set_active_chunks([WEST, CENTER]);
        advance(&mut world, FAR);
        assert_eq!(world.state_at(0, 15, 2), Some(StateId::AIR));
        assert_eq!(world.state_at(0, 15, 3), Some(torch));
        drop(world);
        let mut world = flat(&dir)?;
        world.set_active_chunks([CENTER]);
        advance(&mut world, FAR);
        assert_eq!(world.state_at(0, 15, 2), Some(StateId::AIR));
    }
    Ok(())
}
