use super::*;
use crate::world::{MapKind, coords::ChunkPos, terrain::TerrainConfig};
use std::time::{Duration, Instant};

fn load(world: &mut World, x: i32) {
    world.stream(
        ChunkPos::from_block(x, 3),
        0,
        0,
        16,
        16,
        Instant::now() + Duration::from_secs(10),
    );
}
fn flat() -> World {
    let mut world = World::open_temporary(
        TerrainConfig::from_seed(42).with_height(512),
        MapKind::Superflat,
    )
    .unwrap();
    load(&mut world, -5);
    world
}
#[test]
fn creative_place_pick_remove_and_revisit() {
    let mut world = flat();
    let mut inv = Inventory::default();
    let eye = Vec3::new(-4.5, 9.5, 3.5);
    let down = Vec3::NEG_Y;
    let act = |world: &mut World, inv: &mut Inventory, eye, dir, action| {
        inv.interact(world, &Movement::Free, eye, dir, action)
            .unwrap()
    };
    assert!(!act(
        &mut world,
        &mut inv,
        eye.with_y(7.62),
        down,
        Action::Place
    ));
    assert!(!act(
        &mut world,
        &mut inv,
        eye.with_y(13.),
        down,
        Action::Remove
    ));
    assert!(act(&mut world, &mut inv, eye, down, Action::Place));
    assert_eq!(world.block_at(-5, 6, 3), block::STONE);
    inv.scroll(1);
    assert_eq!(inv.held().block(), block::TORCH);
    let side = Vec3::new(-1.5, 6.5, 3.5);
    assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Place));
    assert_eq!(
        world.state_at(-4, 6, 3).unwrap().resolve().key,
        "torch[lit=true,mount=west]"
    );
    inv.scroll(-1);
    assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Pick));
    assert_eq!(inv.selected, 8);
    assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Remove));
    load(&mut world, 512);
    assert!(world.state_at(-5, 6, 3).is_none());
    load(&mut world, -5);
    assert_eq!(world.block_at(-5, 6, 3), block::STONE);
    assert_eq!(world.block_at(-4, 6, 3), block::AIR);
    assert!(act(&mut world, &mut inv, eye, down, Action::Remove));
    assert_eq!(world.block_at(-5, 6, 3), block::AIR);
    assert!(inv.catalog.iter().all(|&s| s != StateId::AIR));
}
#[test]
fn slab_top_replaces_one_cell_and_checks_the_completed_cube() {
    let mut world = flat();
    let mut inv = Inventory::default();
    inv.slots[0] = StateId::default_for(block::STONE_SLAB).unwrap();
    let eye = Vec3::new(-4.5, 9.5, 3.5);
    let mut place = |world: &mut World, eye, dir| {
        inv.interact(world, &Movement::Free, eye, dir, Action::Place)
            .unwrap()
    };
    assert!(place(&mut world, eye, Vec3::NEG_Y));
    assert!(!place(&mut world, eye.with_y(6.5 + 1.62), Vec3::NEG_Y));
    assert!(place(&mut world, Vec3::new(-1.5, 6.25, 3.5), Vec3::NEG_X));
    assert_eq!(world.block_at(-4, 6, 3), block::STONE_SLAB);
    assert_eq!(world.block_at(-5, 6, 3), block::STONE_SLAB);
    assert!(place(&mut world, eye, Vec3::NEG_Y));
    load(&mut world, 512);
    load(&mut world, -5);
    assert_eq!(world.block_at(-5, 6, 3), block::STONE);
    assert_eq!(world.block_at(-5, 7, 3), block::AIR);
}

#[test]
fn creative_water_and_slab_selection() {
    let mut world = flat();
    let mut inv = Inventory::default();
    let eye = Vec3::new(-4.5, 9.5, 3.5);
    let mut act = |id, action| {
        inv.slots[0] = StateId::default_for(id).unwrap();
        inv.interact(&mut world, &Movement::Free, eye, Vec3::NEG_Y, action)
            .unwrap()
    };
    assert!(act(block::WATER, Action::Place));
    assert!(act(block::WATER, Action::Remove));
    assert!(act(block::SHORT_GRASS, Action::Place));
    assert!(act(block::STONE_SLAB, Action::Place));
    assert!(!act(block::TORCH, Action::Place));
    assert_eq!(world.block_at(-5, 6, 3), block::STONE_SLAB);
    assert_eq!(
        world.target(eye, Vec3::NEG_Y, false).unwrap().normal,
        [0, 1, 0]
    );
}

#[test]
fn touching_slabs_in_different_cells_remain_independent() {
    let mut world = flat();
    let mut inv = Inventory::default();
    let lower = StateId::stone_slab(false);
    let upper = StateId::stone_slab(true);
    assert_eq!(
        inv.catalog
            .iter()
            .filter(|s| s.block() == block::STONE_SLAB)
            .count(),
        1
    );
    inv.slots[0] = lower;
    world.set_block([-6, 6, 3], block::STONE).unwrap();
    // The eye is below the midpoint, but the contact on the wall is above it.
    let side = Vec3::new(-1.5, 6.25, 3.5);
    assert!(
        inv.interact(
            &mut world,
            &Movement::Free,
            side,
            Vec3::new(-3.5, 0.5, 0.),
            Action::Place
        )
        .unwrap()
    );
    assert_eq!(world.state_at(-5, 6, 3), Some(upper));
    let above = Vec3::new(-4.5, 10., 3.5);
    assert!(
        inv.interact(
            &mut world,
            &Movement::Free,
            above,
            Vec3::NEG_Y,
            Action::Place
        )
        .unwrap()
    );
    load(&mut world, 512);
    load(&mut world, -5);
    assert_eq!(world.state_at(-5, 6, 3), Some(upper));
    assert_eq!(world.state_at(-5, 7, 3), Some(lower));
    assert!(
        inv.interact(
            &mut world,
            &Movement::Free,
            above,
            Vec3::NEG_Y,
            Action::Remove
        )
        .unwrap()
    );
    assert_eq!(world.state_at(-5, 7, 3), Some(StateId::AIR));
    assert_eq!(world.state_at(-5, 6, 3), Some(upper));
    assert!(
        inv.interact(
            &mut world,
            &Movement::Free,
            above,
            Vec3::NEG_Y,
            Action::Pick
        )
        .unwrap()
    );
    assert_eq!(inv.held(), lower);
    assert!(
        inv.interact(
            &mut world,
            &Movement::Free,
            side,
            Vec3::NEG_X,
            Action::Place
        )
        .unwrap()
    );
    assert_eq!(world.block_at(-5, 6, 3), block::STONE);
}

#[test]
fn ceiling_places_an_upper_slab_then_fills_only_its_lower_half() {
    let mut world = flat();
    let mut inv = Inventory::default();
    inv.slots[0] = StateId::stone_slab(false);
    world
        .set_state([-5, 11, 3], StateId::stone_slab(false))
        .unwrap();
    let eye = Vec3::new(-4.5, 7.62, 3.5);
    for expected in [
        StateId::stone_slab(true),
        StateId::default_for(block::STONE).unwrap(),
    ] {
        assert!(
            inv.interact(&mut world, &Movement::Free, eye, Vec3::Y, Action::Place)
                .unwrap()
        );
        assert_eq!(world.state_at(-5, 10, 3), Some(expected));
        assert_eq!(world.state_at(-5, 11, 3), Some(StateId::stone_slab(false)));
    }
}
