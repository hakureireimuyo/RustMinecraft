use super::*;

#[test]
fn orbit_and_zoom_keep_the_drawn_cell_under_the_pointer() {
    use crate::panel::TOP;
    let mut live = Live::new().unwrap();
    live.launch(1250).unwrap();
    let Mode::Moving(flight) = &live.mode else {
        panic!()
    };
    let id = flight.id;
    let cursor = |x, y, drag| Input::Cursor {
        width: 800,
        height: 520,
        x,
        y,
        drag,
    };
    live.input(cursor(0., 0., Some((-120., 160.)))).unwrap();
    live.input(Input::Scroll(1.)).unwrap();
    let mut pixels = vec![0; 800 * 520 * 4];
    let view = live.camera.viewport(&mut pixels, 800, 520);
    let pose = live.spaces.get(id).unwrap().pose();
    let point = pose.point_to_world(DVec3::new(0.5, 1., 2.5));
    let screen = view.project(point.as_vec3());
    live.input(cursor(screen.x, screen.y + TOP as f32, None))
        .unwrap();
    let hit = live.aimed().unwrap().0;
    assert_eq!(
        (hit.space, hit.local.cell, hit.local.normal),
        (id, [0, 0, 2], [0, 1, 0])
    );
    assert!(hit.world_point.abs_diff_eq(point, 1e-5));
    live.input(Input::Key(KeyCode::Digit5, false)).unwrap();
    live.press(MouseButton::Right);
    assert_eq!(
        live.spaces.get(id).unwrap().state([0, 1, 2]),
        Ok(StateId::stone_slab(false))
    );
    let edited = live.spaces.clone();
    assert!(live.clear_cursor());
    assert!(!live.press(MouseButton::Left));
    live.input(cursor(700., 200., None)).unwrap();
    assert!(!live.press(MouseButton::Left));
    assert_eq!(live.spaces, edited);
}

#[test]
fn pause_single_step_and_frame_partition_keep_one_gameplay_clock() {
    fn loaded() -> Live {
        let mut live = Live::new().unwrap();
        live.launch(1000).unwrap();
        live.point(253, 347).unwrap();
        live.press(MouseButton::Right);
        live.input(Input::Key(KeyCode::KeyF, false)).unwrap();
        live.input(Input::Key(KeyCode::KeyG, false)).unwrap();
        live
    }
    let mut live = loaded();
    let mut other = loaded();
    let (id, cell) = live.furnace.unwrap();
    live.input(Input::Key(KeyCode::Space, false)).unwrap();
    assert!(!live.tick(10.));
    assert_eq!(live.spaces, other.spaces);
    live.input(Input::Key(KeyCode::ArrowRight, false)).unwrap();
    assert_eq!(
        live.spaces.get(id).unwrap().furnace(cell).unwrap().cook(),
        1
    );
    live.input(Input::Key(KeyCode::Space, false)).unwrap();
    for _ in 0..99 {
        live.advance(Duration::from_millis(50));
    }
    other.tick(5.);
    assert_eq!(live.spaces, other.spaces);
    assert_eq!(live.draw(640, 420), other.draw(640, 420));
    assert_eq!(
        live.aimed().map(|v| v.0.local.cell),
        other.aimed().map(|v| v.0.local.cell)
    );
}

#[test]
fn live_inputs_keep_edits_and_furnace_on_the_moving_platform() {
    let mut live = Live::check().unwrap();
    live.input(Input::Key(KeyCode::KeyD, false)).unwrap();
    let world = live.spaces.get(WORLD).unwrap();
    assert_eq!(world.state([-4, 1, 1]), Ok(block(block::GLOWSTONE)));
    assert_eq!(
        world.state([-3, 1, 0]),
        Ok(block(block::DOOR).toggled().unwrap())
    );
    assert!(world.furnace([-4, 1, 0]).unwrap().burn() > 0);
    assert!(live.furnace.is_none());
}

#[test]
fn preview_rejects_a_split_door_then_moves_only_the_selected_cells() {
    let mut live = Live::new().unwrap();
    let before = live.spaces.clone();
    let world = before.get(WORLD).unwrap();
    let door = at(CENTER, [0, 1, 0]);
    let mut selection = Selection::between(world, ANCHOR, [-2, 1, 1]);
    assert_eq!(selection.validate(&before), Err(Error::PartialObject(door)));
    let object = world.object(door).unwrap();
    selection.toggle(object);
    assert_eq!(selection.cells.len(), 14);
    selection.toggle(object);
    assert_eq!(selection.cells.len(), 12);
    selection.toggle(object);
    let deck = world.object(CENTER).unwrap();
    selection.toggle(deck);
    live.mode = Mode::Select(selection);
    assert_eq!(live.assemble(), Err(Error::BrokenSupport(door)));
    assert_eq!(live.spaces, before);
    let Mode::Select(selection) = &mut live.mode else {
        panic!()
    };
    selection.toggle(deck);
    selection.validate(&before).unwrap();
    live.assemble().unwrap();
    live.advance(Duration::from_secs(2));
    let Mode::Moving(flight) = &live.mode else {
        panic!()
    };
    let platform = live.spaces.get(flight.id).unwrap();
    assert_eq!(platform.occupied().count(), 14);
    assert!(platform.pose().cell_center([1, 0, 1]).y > 2.);
    let dock = live.spaces.get(WORLD).unwrap();
    assert_eq!(dock.occupied().count(), 4);
    assert_eq!(dock.state([-1, 0, 0]), Ok(block(block::STONE)));
    assert_eq!(live.spaces.get(live.reference), before.get(live.reference));
    set(&mut live.spaces, ANCHOR, block(block::STONE)).unwrap();
    let blocked = live.spaces.clone();
    assert_eq!(live.dock(), Err(Error::Occupied(ANCHOR)));
    assert_eq!(live.spaces, blocked);
    set(&mut live.spaces, ANCHOR, content::block::StateId::AIR).unwrap();
    live.dock().unwrap();
    assert_eq!(live.spaces.get(WORLD), before.get(WORLD));
}
