use super::*;
use content::block::{self, Facing, Mount};
use glam::DQuat;
use simulation::{Item, ReadError, Stack};
use std::f64::consts::{FRAC_PI_2, PI};

const WORLD: SpaceId = SpaceId::WORLD;

fn bounds() -> Region {
    Region::new([-32; 3], [32; 3]).unwrap()
}

fn block(id: block::BlockId) -> StateId {
    StateId::default_for(id).unwrap()
}

fn set(spaces: &mut Spaces, id: SpaceId, cell: Cell, state: StateId) {
    spaces
        .edit(id, Intent::Set { cell, state }, &mut Bag::default())
        .unwrap();
}

#[test]
fn arbitrary_pose_preserves_points_rays_and_signed_section_boundaries() {
    let rotation =
        DQuat::from_rotation_y(0.73) * DQuat::from_rotation_x(-0.31) * DQuat::from_rotation_z(0.5);
    let offset = DVec3::new(13.5, -2.25, 7.75);
    let pose = Pose::new(offset, rotation * 2.).unwrap();
    let mut spaces = Spaces::new(bounds());
    let a = spaces.add_local(bounds(), pose);
    let cell = [-17, -1, 16];
    set(&mut spaces, a, cell, block(block::STONE));
    let grid = spaces.get(a).unwrap();
    assert_eq!(
        grid.occupied().collect::<Vec<_>>(),
        [(cell, block(block::STONE))]
    );
    assert_eq!(grid.cell_at(pose.cell_center(cell)), Some(cell));
    let center = DVec3::new(-16.5, -0.5, 16.5);
    let eye = offset + rotation * (center - DVec3::X * 3.);
    let dir = rotation * DVec3::X;
    let hit = spaces.pick(eye, dir * 5., false).unwrap();
    assert_eq!((hit.space, hit.local.cell), (a, cell));
    assert_eq!(hit.local.normal, [-1, 0, 0]);
    assert!(hit.world_normal.abs_diff_eq(-dir, 1e-12));
    assert!(
        pose.point_to_local(hit.world_point)
            .abs_diff_eq(center - DVec3::X * 0.5, 1e-6)
    );
    assert_eq!(spaces.set_pose(WORLD, pose), Err(Error::FixedWorld));
    assert_eq!(spaces.disassemble(a), Err(Error::Misaligned));
}

#[test]
fn invalid_input_and_half_open_bounds() {
    assert_eq!(
        Pose::new(DVec3::NAN, DQuat::IDENTITY),
        Err(Error::InvalidPose)
    );
    assert_eq!(
        Pose::new(DVec3::ZERO, DQuat::from_xyzw(0., 0., 0., 0.)),
        Err(Error::InvalidPose)
    );
    assert_eq!(Region::new([0; 3], [1, 0, 1]), Err(Error::InvalidBounds));
    let mut spaces = Spaces::new(bounds());
    let grid = spaces.get(WORLD).unwrap();
    assert_eq!(
        grid.cell_at(DVec3::new(-0.1, -32., 31.99)),
        Some([-1, -32, 31])
    );
    assert_eq!(grid.cell_at(DVec3::X * 32.), None);
    assert_eq!(grid.cell_at(DVec3::NAN), None);
    assert_eq!(grid.state([0, 32, 0]), Err(ReadError::OutOfBounds));
    let intent = Intent::Set {
        cell: [0, 31, 0],
        state: block(block::DOOR),
    };
    assert_eq!(
        spaces.edit(WORLD, intent, &mut Bag::default()),
        Err(Error::Rule(Rejected::Read(ReadError::OutOfBounds)))
    );
    assert_eq!(spaces.get(WORLD).unwrap().occupied().count(), 0);
}

#[test]
fn closest_shape_wins_across_overlapping_grids_and_empty_half_slabs() {
    let mut spaces = Spaces::new(bounds());
    let small = Region::new([0; 3], [1; 3]).unwrap();
    let a = spaces.add_local(small, Pose::new(DVec3::X * 3., DQuat::IDENTITY).unwrap());
    let b = spaces.add_local(small, Pose::new(DVec3::X * 2., DQuat::IDENTITY).unwrap());
    set(&mut spaces, WORLD, [6, 0, 0], block(block::STONE));
    set(&mut spaces, a, [0; 3], block(block::GLASS));
    set(&mut spaces, b, [0; 3], StateId::stone_slab(false));
    let pick = |s: &Spaces, y| {
        s.pick(DVec3::new(0., y, 0.5), DVec3::X, false)
            .unwrap()
            .space
    };
    assert_eq!(pick(&spaces, 0.25), b);
    assert_eq!(pick(&spaces, 0.75), a);
    spaces.set_pose(a, spaces.get(b).unwrap().pose()).unwrap();
    assert_eq!(pick(&spaces, 0.25), a);
    set(&mut spaces, a, [0; 3], StateId::AIR);
    assert_eq!(pick(&spaces, 0.75), WORLD);
    assert!(
        spaces
            .pick(DVec3::new(-0.1, 0.75, 0.5), DVec3::X, false)
            .is_none()
    );
}

#[test]
fn camera_segment_and_player_reach_end_at_the_model_surface() {
    let mut spaces = Spaces::new(bounds());
    set(&mut spaces, WORLD, [0; 3], StateId::stone_slab(false));
    let eye = DVec3::new(0.5, 10., 0.5);
    assert!(spaces.pick(eye, DVec3::NEG_Y, false).is_none());
    for end in [9.25, f64::NAN, f64::INFINITY, -1.] {
        assert!(
            spaces
                .pick_with_reach(eye, DVec3::NEG_Y, false, end)
                .is_none()
        );
    }
    let hit = spaces
        .pick_with_reach(eye, DVec3::NEG_Y, false, 9.5)
        .unwrap();
    assert_eq!(hit.world_point, DVec3::splat(0.5));
}

#[test]
fn long_oblique_camera_rays_hit_rotating_face_centers() {
    let mut spaces = Spaces::new(bounds());
    let a = spaces.add_local(bounds(), Pose::IDENTITY);
    set(&mut spaces, a, [0; 3], block(block::STONE));
    for degree in 0..360 {
        let angle = f64::from(degree).to_radians();
        let rotation = DQuat::from_rotation_y(angle) * DQuat::from_rotation_z(0.2 * angle.sin());
        let direction = DVec3::new(0.4, -0.7, -0.8).normalize();
        let pose = Pose::new(DVec3::new(2.4, 3.6, -1.9), rotation).unwrap();
        spaces.set_pose(a, pose).unwrap();
        let center = pose.point_to_world(DVec3::new(0.5, 1., 0.5));
        let origin = center - 48. * direction;
        let hit = spaces.pick_with_reach(origin, direction, false, 96.);
        assert_eq!(hit.map(|h| h.local.normal), Some([0, 1, 0]), "yaw {degree}");
    }
}

#[test]
fn far_world_ray_retains_fractional_model_coordinates() {
    let x = 100_000_000;
    let mut spaces = Spaces::new(Region::new([x, 0, 0], [x + 16, 16, 16]).unwrap());
    set(&mut spaces, WORLD, [x + 3, 0, 0], block(block::STONE));
    let eye = DVec3::new(f64::from(x) + 0.25, 0.5, 0.5);
    assert_eq!(spaces.pick(eye, DVec3::X, false).unwrap().distance, 2.75);
}

#[test]
fn partial_selection_or_cut_support_rejects_before_any_transfer() {
    let mut spaces = Spaces::new(bounds());
    let base = [-1, 14, 0];
    let door = [-1, 15, 0];
    let top = [-1, 16, 0];
    set(&mut spaces, WORLD, base, block(block::STONE));
    set(&mut spaces, WORLD, door, block(block::DOOR));
    let before = spaces.clone();
    for (cells, expected) in [
        (vec![top], Error::PartialObject(door)),
        (vec![base, door], Error::PartialObject(door)),
        (vec![door, top], Error::BrokenSupport(door)),
        (vec![base], Error::BrokenSupport(door)),
        (vec![base, door, top, [32; 3]], Error::Outside([32; 3])),
        (vec![[0; 3]], Error::EmptySelection),
    ] {
        assert_eq!(
            spaces.preview_assembly(base, bounds(), cells.iter().copied()),
            Err(expected)
        );
        assert_eq!(spaces.assemble(base, bounds(), cells), Err(expected));
        assert_eq!(spaces, before);
    }
    let preview = spaces
        .preview_assembly(base, bounds(), [base, door, top, top, [0; 3]])
        .unwrap();
    assert_eq!(preview.len(), 3);
    assert_eq!(spaces, before);
    let id = spaces.assemble(base, bounds(), preview).unwrap();
    assert_eq!(
        spaces.get(id).unwrap().object([0, 2, 0]).unwrap().root,
        [0, 1, 0]
    );
    spaces.disassemble(id).unwrap();
    assert_eq!(spaces.get(WORLD), before.get(WORLD));
    assert_eq!(spaces.disassemble(id), Err(Error::MissingSpace(id)));
    assert_ne!(
        spaces.assemble(base, bounds(), [base, door, top]).unwrap(),
        id
    );
}

#[test]
fn docking_checks_orientation_support_and_all_cells_before_commit() {
    let mut spaces = Spaces::new(bounds());
    let id = spaces.add_local(bounds(), Pose::IDENTITY);
    let torch = block(block::TORCH)
        .with_mount(Mount::Wall(Facing::West))
        .unwrap();
    set(&mut spaces, id, [0; 3], block(block::STONE));
    set(&mut spaces, id, [1, 0, 0], torch);
    set(&mut spaces, id, [0, 0, 1], block(block::BENCH));
    for (origin, rotation, expected) in [
        (DVec3::X * 0.5, DQuat::IDENTITY, Error::Misaligned),
        (
            DVec3::ZERO,
            DQuat::from_rotation_x(FRAC_PI_2),
            Error::Unrepresentable([1, 0, 0]),
        ),
        (DVec3::X * 31., DQuat::IDENTITY, Error::Outside([1, 0, 0])),
    ] {
        spaces
            .set_pose(id, Pose::new(origin, rotation).unwrap())
            .unwrap();
        let before = spaces.clone();
        assert_eq!(spaces.disassemble(id), Err(expected));
        assert_eq!(spaces, before);
    }
    spaces
        .set_pose(
            id,
            Pose::new(DVec3::ZERO, DQuat::from_rotation_y(PI)).unwrap(),
        )
        .unwrap();
    let obstruction = [-1, 0, -2];
    set(&mut spaces, WORLD, obstruction, block(block::SAND));
    let before = spaces.clone();
    assert_eq!(spaces.disassemble(id), Err(Error::Occupied(obstruction)));
    assert_eq!(spaces, before);
    set(&mut spaces, WORLD, obstruction, StateId::AIR);
    spaces.disassemble(id).unwrap();
    let world = spaces.get(WORLD).unwrap();
    assert_eq!(
        world.state([-2, 0, -1]).unwrap().support_offset(),
        Some([1, 0, 0])
    );
    let bench = world.object(obstruction).unwrap();
    assert_eq!(bench.root, [-2, 0, -2]);
    assert_eq!(bench.state.facing(), Some(Facing::South));
}

#[test]
fn turned_over_slab_swaps_halves_but_sideways_slab_cannot_dock() {
    let mut spaces = Spaces::new(bounds());
    let id = spaces.add_local(bounds(), Pose::IDENTITY);
    set(&mut spaces, id, [0; 3], StateId::stone_slab(false));
    spaces
        .set_pose(
            id,
            Pose::new(DVec3::ZERO, DQuat::from_rotation_z(FRAC_PI_2)).unwrap(),
        )
        .unwrap();
    assert_eq!(spaces.disassemble(id), Err(Error::Unrepresentable([0; 3])));
    spaces
        .set_pose(
            id,
            Pose::new(DVec3::ZERO, DQuat::from_rotation_z(PI)).unwrap(),
        )
        .unwrap();
    spaces.disassemble(id).unwrap();
    assert_eq!(
        spaces.get(WORLD).unwrap().state([-1, -1, 0]),
        Ok(StateId::stone_slab(true))
    );
}

#[test]
fn failed_furnace_recovery_preserves_local_inventory_and_voxels() {
    let mut spaces = Spaces::new(bounds());
    let id = spaces.add_local(bounds(), Pose::IDENTITY);
    let cell = [0; 3];
    set(&mut spaces, id, cell, block(block::FURNACE));
    let mut bag = Bag::default()
        .insert(Stack::new(Item::Sand, 1).unwrap())
        .unwrap();
    spaces
        .transfer(id, cell, &mut bag, Transfer::Deposit { index: 0, count: 1 })
        .unwrap();
    let full = Bag::from_slots([Some(Stack::new(Item::Glass, 64).unwrap()); 9]);
    bag = full;
    let before = spaces.clone();
    let intent = Intent::Remove {
        cell,
        expected: spaces.get(id).unwrap().object(cell).unwrap(),
    };
    assert_eq!(
        spaces.edit(id, intent, &mut bag),
        Err(Error::Inventory("BAG FULL"))
    );
    assert_eq!(spaces, before);
    assert_eq!(bag, full);
}

#[test]
fn removed_local_cells_leave_holes_and_a_new_world_furnace_inherits_nothing() {
    let mut spaces = Spaces::new(bounds());
    let start = [-1, 0, 0];
    let middle = [0; 3];
    let end = [1, 0, 0];
    set(&mut spaces, WORLD, start, block(block::FURNACE));
    set(&mut spaces, WORLD, middle, block(block::STONE));
    set(&mut spaces, WORLD, end, block(block::STONE));
    let mut bag = Bag::default()
        .insert(Stack::new(Item::Sand, 2).unwrap())
        .unwrap();
    spaces
        .transfer(
            WORLD,
            start,
            &mut bag,
            Transfer::Deposit { index: 0, count: 2 },
        )
        .unwrap();
    let original = spaces.get(WORLD).unwrap().furnace(start).unwrap();
    let id = spaces
        .assemble(middle, bounds(), [start, middle, end])
        .unwrap();
    set(&mut spaces, WORLD, start, block(block::FURNACE));
    set(&mut spaces, WORLD, middle, block(block::GLASS));
    let intent = Intent::Remove {
        cell: middle,
        expected: spaces.get(id).unwrap().object(middle).unwrap(),
    };
    spaces.edit(id, intent, &mut bag).unwrap();
    assert_eq!(spaces.iter().count(), 2);
    assert_eq!(
        spaces.get(WORLD).unwrap().furnace(start),
        Some(Default::default())
    );
    assert_eq!(spaces.disassemble(id), Err(Error::Occupied(start)));
    set(&mut spaces, WORLD, start, StateId::AIR);
    spaces.disassemble(id).unwrap();
    let world = spaces.get(WORLD).unwrap();
    assert_eq!(world.furnace(start), Some(original));
    assert_eq!(world.state(middle), Ok(block(block::GLASS)));
    assert_eq!(world.state(end), Ok(block(block::STONE)));
}
