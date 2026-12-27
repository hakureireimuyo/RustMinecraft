//! Run the same public operations as the game without a world generator, storage or a window.
use mc_content::block::{self, Facing, Mount, StateId};
use mc_simulation::{Body, Cell, Change, Hit, Intent, ReadError, Rejected, item_for, plan};
use std::collections::BTreeMap;

const BODY: Body = Body {
    feet: [4., 15., 4.],
    height: 1.8,
    half_width: 0.3,
};
const BASE: Cell = [0, 15, 0];
const ABOVE: Cell = [0, 16, 0];
const UP: Cell = [0, 1, 0];

fn state(id: block::BlockId) -> StateId {
    StateId::default_for(id).unwrap()
}

fn place(hit: StateId, normal: Cell, held: StateId) -> Intent {
    Intent::Place {
        hit: Hit {
            cell: BASE,
            state: hit,
            normal,
            local_y: 0.5,
        },
        held,
        look_xz: [0., 0.],
        body: BODY,
    }
}

#[derive(Clone)]
struct Scene(BTreeMap<Cell, StateId>);

impl Scene {
    fn apply(&mut self, intent: Intent) -> Result<Vec<Change>, Rejected> {
        let changes = plan(intent, |p| {
            self.0.get(&p).copied().ok_or(ReadError::Unavailable)
        })?;
        for change in &changes {
            assert_eq!(
                self.0.insert(change.cell, change.after),
                Some(change.before)
            );
        }
        Ok(changes)
    }
}

#[test]
fn placement_and_admin_removal_agree_across_chunk_and_section_edges() {
    let stone = state(block::STONE);
    let mut scene = Scene(BTreeMap::from([
        (BASE, stone),
        (ABOVE, StateId::AIR),
        ([-1, 15, 0], StateId::AIR),
        ([0, 15, -1], StateId::AIR),
        (
            [1, 15, 0],
            StateId::from_key("torch[lit=true,mount=east]").unwrap(),
        ),
    ]));
    let off = StateId::from_key("torch[lit=false,mount=floor]").unwrap();
    for (normal, mount) in [
        (UP, Mount::Floor),
        ([-1, 0, 0], Mount::Wall(Facing::East)),
        ([0, 0, -1], Mount::Wall(Facing::South)),
    ] {
        let placed = scene.apply(place(stone, normal, off)).unwrap()[0].after;
        assert_eq!(placed, off.with_mount(mount).unwrap());
        assert_eq!(item_for(placed), off);
    }
    let glass = state(block::GLASS);
    assert_eq!(
        scene
            .apply(Intent::Set {
                cell: BASE,
                state: glass
            })
            .unwrap()
            .len(),
        1
    );
    let player = scene
        .clone()
        .apply(Intent::Remove {
            cell: BASE,
            expected: glass,
        })
        .unwrap();
    let admin = Intent::Set {
        cell: BASE,
        state: StateId::AIR,
    };
    assert_eq!(scene.apply(admin).unwrap(), player);
    assert_eq!(player.len(), 4);
    assert!(player.iter().all(|change| change.after == StateId::AIR));
    assert_eq!(scene.0[&[1, 15, 0]].block(), block::TORCH);
    assert!(scene.apply(admin).unwrap().is_empty());
}

#[test]
fn stale_unavailable_and_out_of_bounds_reads_do_not_turn_into_air() {
    let stone = state(block::STONE);
    let torch = state(block::TORCH);
    let mut scene = Scene(BTreeMap::from([(BASE, stone)]));
    let missing = Err(Rejected::Read(ReadError::Unavailable));
    assert_eq!(scene.apply(place(stone, UP, torch)), missing);
    assert_eq!(
        scene.apply(place(torch, UP, stone)),
        Err(Rejected::StaleHit)
    );
    assert_eq!(
        scene.apply(Intent::Remove {
            cell: BASE,
            expected: torch
        }),
        Err(Rejected::StaleHit)
    );
    let grass = state(block::SHORT_GRASS);
    scene.0.insert(BASE, grass);
    assert_eq!(scene.apply(place(grass, UP, torch)), missing);
    assert_eq!(scene.0[&BASE], grass);
    let mut intent = place(stone, [1, 0, 0], torch);
    let Intent::Place { hit, .. } = &mut intent else {
        unreachable!()
    };
    hit.cell[0] = i32::MAX;
    assert_eq!(
        plan(intent, |_| Ok(stone)),
        Err(Rejected::Read(ReadError::OutOfBounds))
    );
}

#[test]
fn slab_merge_checks_the_finished_shape_and_support_uses_registration() {
    let lower = StateId::stone_slab(false);
    let mut scene = Scene(BTreeMap::from([(BASE, lower), (ABOVE, StateId::AIR)]));
    assert_eq!(
        scene.apply(place(lower, UP, state(block::TORCH))),
        Err(Rejected::Unsupported)
    );
    let mut blocked = place(lower, UP, lower);
    let Intent::Place { body, .. } = &mut blocked else {
        unreachable!()
    };
    body.feet = [0.5, 15.5, 0.5];
    assert_eq!(scene.apply(blocked), Err(Rejected::Overlap));
    assert_eq!(scene.0[&BASE], lower);
    let changes = scene.apply(place(lower, UP, lower)).unwrap();
    assert_eq!(
        changes,
        [Change {
            cell: BASE,
            before: lower,
            after: state(block::STONE)
        }]
    );
    scene
        .apply(place(state(block::STONE), UP, state(block::LAVENDER)))
        .unwrap();
    scene
        .apply(Intent::Set {
            cell: BASE,
            state: lower,
        })
        .unwrap();
    assert_eq!(scene.0[&ABOVE], StateId::AIR);
}

#[test]
fn furnace_faces_the_actor_and_pick_returns_one_item() {
    let furnace = state(block::FURNACE);
    for (look, side) in [
        ([0., 0.], Facing::North),
        ([0.1, 1.], Facing::North),
        ([-1., 0.], Facing::East),
        ([0., -1.], Facing::South),
        ([1., 0.], Facing::West),
    ] {
        let stone = state(block::STONE);
        let mut scene = Scene(BTreeMap::from([(BASE, stone), (ABOVE, StateId::AIR)]));
        let mut intent = place(stone, UP, furnace);
        let Intent::Place { look_xz, .. } = &mut intent else {
            unreachable!()
        };
        *look_xz = look;
        let placed = scene.apply(intent).unwrap()[0].after;
        assert_eq!(placed.facing(), Some(side));
        assert_eq!(item_for(placed), furnace);
    }
}
