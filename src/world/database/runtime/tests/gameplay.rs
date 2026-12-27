use super::*;
use crate::world::block::{Facing, StateId};
use mc_simulation::{Bag, Furnace, Item, Slot, Stack, Transfer};

const ROOT: [i32; 3] = [-1, 31, 3];
const PAGE: ChunkPos = ChunkPos::new(-1, 0);
const FAR: ChunkPos = ChunkPos::new(80, 80);

fn play(dir: &Temp) -> Result<World> {
    let (mut world, _) = World::open_saved(
        &dir.0,
        TerrainConfig::from_seed(42).with_height(512),
        MapKind::Superflat,
    )?;
    advance(&mut world, PAGE);
    Ok(world)
}

fn step(world: &mut World, n: u64) -> Result<()> {
    world.advance_simulation(Duration::from_millis(n * 50))
}

fn sql(world: &World, statement: &str) -> Result<()> {
    let db = world.database.as_ref().unwrap().storage.lock().unwrap();
    db.session.db.execute_batch(statement)?;
    Ok(())
}

fn saved(world: &World) -> Result<(i64, Bag, Furnace)> {
    let db = world.database.as_ref().unwrap().storage.lock().unwrap();
    let page = db.session.load(PAGE)?.unwrap();
    Ok((
        db.session.header.revision,
        db.session.header.bag,
        page.entities.get(&ROOT).copied().unwrap_or_default(),
    ))
}

fn load(world: &mut World) -> Result<()> {
    world.set_block(ROOT, block::FURNACE)?;
    assert_eq!(world.furnace(ROOT)?, Furnace::default());
    assert!(world.chunk(PAGE).unwrap().entities.is_empty());
    for (item, count) in [(Item::Sand, 3), (Item::JungleLog, 1)] {
        world.give(Stack::new(item, count)?)?;
        world.transfer(ROOT, Transfer::Deposit { index: 0, count })?;
    }
    assert_eq!(world.bag(), Bag::default());
    Ok(())
}

#[test]
fn furnace_freezes_on_departure_and_resumes_only_in_ready_active_regions() -> Result<()> {
    let dir = Temp::new();
    let mut world = play(&dir)?;
    load(&mut world)?;
    world.set_active_chunks([PAGE, PAGE]);
    advance(&mut world, PAGE);
    world.edited.clear();
    let state = StateId::default_for(block::FURNACE).unwrap();
    assert!(world.controls.light(ROOT, state, 0).is_none());
    step(&mut world, 1)?;
    assert!(world.controls.light(ROOT, state, 0).is_some());
    let ignition = saved(&world)?;
    for _ in 0..36 {
        step(&mut world, 1)?;
    }
    assert_eq!(saved(&world)?, ignition, "timer-only steps touched SQLite");
    assert!(world.edited.is_empty());
    assert_eq!(world.furnace(ROOT)?.cook(), 37);
    advance(&mut world, FAR);
    step(&mut world, 5)?;
    let hot = world.furnace(ROOT)?;
    assert_eq!(hot.cook(), 42);
    world.set_active_chunks([]);
    advance(&mut world, FAR);
    assert!(world.chunk(PAGE).is_none());
    assert!(world.furnace(ROOT).is_err());
    assert!(!world.controls.powered.contains_key(&ROOT));
    step(&mut world, 20_000)?;
    drop(world);

    let mut world = play(&dir)?;
    assert_eq!(world.furnace(ROOT)?, hot);
    assert!(world.controls.light(ROOT, state, 0).is_some());
    step(&mut world, 57)?;
    let before = world.furnace(ROOT)?;
    assert_eq!(before.cook(), 99);
    world.save_progress(WorldState {
        elapsed_seconds: 800.,
    })?;
    drop(world);
    let mut world = play(&dir)?;
    assert_eq!(world.furnace(ROOT)?, before);
    step(&mut world, 1)?;
    assert_eq!(
        world.furnace(ROOT)?.stack(Slot::Output),
        Some(Stack::new(Item::Glass, 1)?)
    );
    step(&mut world, 100)?;
    assert!(world.controls.light(ROOT, state, 0).is_none());
    let done = world.furnace(ROOT)?;
    assert_eq!(done.stack(Slot::Output), Some(Stack::new(Item::Glass, 2)?));
    assert_eq!(done.stack(Slot::Input), Some(Stack::new(Item::Sand, 1)?));
    step(&mut world, 999)?;
    assert_eq!(world.furnace(ROOT)?, done);
    world.transfer(
        ROOT,
        Transfer::Withdraw {
            slot: Slot::Output,
            count: 2,
        },
    )?;
    assert!(
        world
            .transfer(
                ROOT,
                Transfer::Withdraw {
                    slot: Slot::Output,
                    count: 1
                }
            )
            .is_err()
    );
    drop(world);
    let world = play(&dir)?;
    assert_eq!(world.bag().slots()[0], Some(Stack::new(Item::Glass, 2)?));
    assert_eq!(world.furnace(ROOT)?.stack(Slot::Output), None);
    Ok(())
}

#[test]
fn failure_rolls_back_player_machine_and_voxels_then_retry_commits_once() -> Result<()> {
    let dir = Temp::new();
    let mut world = play(&dir)?;
    load(&mut world)?;
    let original = saved(&world)?;
    sql(
        &world,
        "CREATE TEMP TRIGGER stop_update BEFORE UPDATE ON block_entities
        BEGIN SELECT RAISE(ABORT,'entity update'); END;",
    )?;
    assert!(step(&mut world, 1).is_err());
    assert!(!world.controls.powered.contains_key(&ROOT));
    assert!(
        world
            .transfer(
                ROOT,
                Transfer::Withdraw {
                    slot: Slot::Input,
                    count: 1
                }
            )
            .is_err()
    );
    assert_eq!(world.bag(), original.1);
    assert_eq!(world.furnace(ROOT)?, original.2);
    assert_eq!(saved(&world)?, original);
    sql(&world, "DROP TRIGGER stop_update")?;
    step(&mut world, 99)?;
    let before = saved(&world)?;
    sql(&world, "PRAGMA query_only=ON")?;
    assert!(step(&mut world, 1).is_err());
    assert_eq!(saved(&world)?, before);
    assert_eq!(world.furnace(ROOT)?, before.2);
    sql(&world, "PRAGMA query_only=OFF")?;
    step(&mut world, 1)?;
    step(&mut world, 5)?;
    let hot = world.furnace(ROOT)?;
    let east = StateId::default_for(block::FURNACE)
        .unwrap()
        .with_facing(Facing::East)
        .unwrap();
    world.set_state(ROOT, east)?;
    assert_eq!(world.furnace(ROOT)?, hot);
    assert_eq!(world.controls.powered.get(&ROOT), Some(&east));
    assert_eq!(
        world.controls.light(ROOT, east, 0).unwrap().0.to_array(),
        east.resolve().model.lights[0].position
    );
    world.set_model_light(ROOT, "fire", 0.)?;
    assert!(world.controls.light(ROOT, east, 0).is_none());
    world.clear_model_controls(ROOT);
    assert!(world.controls.light(ROOT, east, 0).is_some());
    sql(
        &world,
        "CREATE TEMP TRIGGER stop_delete BEFORE DELETE ON block_entities
        BEGIN SELECT RAISE(ABORT,'entity delete'); END;",
    )?;
    let before = saved(&world)?;
    assert!(world.set_block(ROOT, block::AIR).is_err());
    assert_eq!(world.state_at(-1, 31, 3), Some(east));
    assert_eq!(saved(&world)?, before);
    assert_eq!(world.bag(), Bag::default());
    sql(&world, "DROP TRIGGER stop_delete")?;
    world.set_block(ROOT, block::STONE)?;
    let recovered = hot.recover(Bag::default())?;
    assert_eq!(world.bag(), recovered);
    assert!(world.chunk(PAGE).unwrap().entities.is_empty());
    assert!(!world.controls.powered.contains_key(&ROOT));
    drop(world);
    let mut world = play(&dir)?;
    assert_eq!(world.bag(), recovered);
    world.set_block(ROOT, block::FURNACE)?;
    assert_eq!(world.furnace(ROOT)?, Furnace::default());
    Ok(())
}

#[test]
fn two_chunks_finish_together_or_retry_from_the_same_timer_checkpoint() -> Result<()> {
    let dir = Temp::new();
    let mut world = play(&dir)?;
    load(&mut world)?;
    let east = [0, 31, 3];
    world.set_block(east, block::FURNACE)?;
    for (item, count) in [(Item::Sand, 3), (Item::JungleLog, 1)] {
        world.give(Stack::new(item, count)?)?;
        world.transfer(east, Transfer::Deposit { index: 0, count })?;
    }
    step(&mut world, 1)?;
    let ignition = saved(&world)?;
    step(&mut world, 98)?;
    let almost = world.furnace(ROOT)?;
    assert_eq!(almost.cook(), 99);
    assert_eq!(world.furnace(east)?, almost);

    // The western root sorts first. Abort the second update after the first ran.
    sql(
        &world,
        "CREATE TEMP TRIGGER stop_east BEFORE UPDATE ON block_entities WHEN OLD.x=0
        BEGIN SELECT RAISE(ABORT,'east furnace'); END;",
    )?;
    assert!(step(&mut world, 1).is_err());
    assert_eq!(saved(&world)?, ignition);
    for cell in [ROOT, east] {
        assert_eq!(world.furnace(cell)?, almost);
    }
    sql(&world, "DROP TRIGGER stop_east")?;
    step(&mut world, 1)?;
    assert_eq!(saved(&world)?.0, ignition.0 + 1);
    drop(world);

    let world = play(&dir)?;
    for cell in [ROOT, east] {
        let done = world.furnace(cell)?;
        assert_eq!(done, almost.advance(1));
        assert_eq!(done.stack(Slot::Output), Some(Stack::new(Item::Glass, 1)?));
    }
    assert_eq!(world.bag(), Bag::default());
    Ok(())
}

#[test]
fn bag_capacity_refuses_whole_removal_and_timer_overlay_survives_failed_save() -> Result<()> {
    let dir = Temp::new();
    let mut world = play(&dir)?;
    load(&mut world)?;
    for _ in 0..9 {
        world.give(Stack::new(Item::Glass, 64)?)?;
    }
    let full = world.bag();
    assert_eq!(
        world.set_block(ROOT, block::AIR).unwrap_err().to_string(),
        "BAG FULL"
    );
    assert_eq!(world.bag(), full);
    step(&mut world, 1)?;
    step(&mut world, 39)?;
    let hot = world.furnace(ROOT)?;
    sql(&world, "PRAGMA query_only=ON")?;
    assert!(world.save_progress(WorldState::default()).is_err());
    // At five chunks the full page remains visible at either detail setting.
    for detail in [32, 128] {
        world.advance_stream(ChunkPos::new(4, 0), detail, 192, 0, 0, Instant::now());
        step(&mut world, 600)?;
    }
    assert!(world.furnace(ROOT).is_err());
    assert_eq!(world.chunk(PAGE).unwrap().entities[&ROOT], hot);
    let db = world.database.as_ref().unwrap();
    let slot = db.reader().load(PAGE, GenerationTarget::Full)?.unwrap();
    world.advance_stream(PAGE, 0, 0, 0, 0, Instant::now());
    world.install_slot(PAGE, slot);
    assert_eq!(world.furnace(ROOT)?, hot);
    sql(&world, "PRAGMA query_only=OFF")?;
    world.save_progress(WorldState::default())?;
    assert_eq!(saved(&world)?.2, hot);
    Ok(())
}
