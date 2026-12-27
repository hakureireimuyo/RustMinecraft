//! Run the same public operations as the game without a world generator, storage or a window.
use glam::{Vec2, Vec3};
use mc_content::block::{self, Facing, Mount, StateId};
use mc_simulation::{Body, Cell, Change, Hit, Intent, Object, ReadError, Rejected, item_for, plan};
use std::collections::BTreeMap;

const BODY: Body = Body {
    feet: Vec3::new(4., 15., 4.),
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
            object: Object {
                root: BASE,
                state: hit,
            },
            normal,
            local_y: 0.5,
        },
        held,
        look_xz: Vec2::ZERO,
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
            expected: Object {
                root: BASE,
                state: glass,
            },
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
            expected: Object {
                root: BASE,
                state: torch
            }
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
    hit.object.root = hit.cell;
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
    body.feet = Vec3::new(0.5, 15.5, 0.5);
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
        (Vec2::ZERO, Facing::North),
        (Vec2::new(0.1, 1.), Facing::North),
        (Vec2::new(-1., 0.), Facing::East),
        (Vec2::new(0., -1.), Facing::South),
        (Vec2::new(1., 0.), Facing::West),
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

#[test]
fn both_halves_share_one_switch_and_lose_support_together() {
    let stone = state(block::STONE);
    let floor = [0, 14, 0];
    let mut scene = Scene(BTreeMap::from([
        (floor, stone),
        (BASE, StateId::AIR),
        (ABOVE, StateId::AIR),
    ]));
    let door = state(block::DOOR);
    let mut intent = place(stone, UP, door);
    let Intent::Place { hit, look_xz, .. } = &mut intent else {
        unreachable!()
    };
    hit.cell = floor;
    hit.object.root = floor;
    *look_xz = Vec2::new(-1., 0.);
    assert_eq!(scene.apply(intent).unwrap().len(), 2);
    let closed = door.with_facing(Facing::East).unwrap();
    let open = closed.toggled().unwrap();
    assert_eq!(scene.0[&BASE], closed);
    let member = scene.0[&ABOVE];
    assert_eq!(member.member_offset(), Some(UP));
    let mut click = place(closed, UP, stone);
    let Intent::Place { hit, .. } = &mut click else {
        unreachable!()
    };
    hit.cell = ABOVE;
    assert_eq!(
        scene.apply(click).unwrap(),
        [Change {
            cell: BASE,
            before: closed,
            after: open
        }]
    );
    assert_eq!(scene.0[&ABOVE], member);
    assert_eq!(item_for(open), door);
    assert_eq!(scene.apply(click), Err(Rejected::StaleHit));
    assert_eq!(
        scene.apply(Intent::Remove {
            cell: ABOVE,
            expected: Object {
                root: BASE,
                state: closed
            }
        }),
        Err(Rejected::StaleHit)
    );
    let mut close = place(open, UP, stone);
    let Intent::Place { body, .. } = &mut close else {
        unreachable!()
    };
    body.feet = Vec3::new(0.95, 16., 0.5);
    assert_eq!(scene.apply(close), Err(Rejected::Overlap));
    assert_eq!(scene.apply(place(open, UP, stone)).unwrap().len(), 1);
    let mut removed = scene.clone();
    assert_eq!(
        removed
            .apply(Intent::Remove {
                cell: ABOVE,
                expected: Object {
                    root: BASE,
                    state: closed
                }
            })
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        scene
            .apply(Intent::Set {
                cell: floor,
                state: StateId::AIR
            })
            .unwrap()
            .len(),
        3
    );
    assert!(scene.0.values().all(|&s| s == StateId::AIR));
}

#[test]
fn members_are_mandatory_and_cannot_overwrite_a_neighbor_or_be_placed_directly() {
    let door = state(block::DOOR);
    let set = Intent::Set {
        cell: BASE,
        state: door,
    };
    let mut scene = Scene(BTreeMap::from([(BASE, StateId::AIR)]));
    assert_eq!(
        scene.apply(set),
        Err(Rejected::Read(ReadError::Unavailable))
    );
    scene.0.insert(ABOVE, state(block::STONE));
    assert_eq!(scene.apply(set), Err(Rejected::Blocked));
    assert_eq!(scene.0[&BASE], StateId::AIR);
    scene.0.insert(ABOVE, StateId::AIR);
    let marker = door.members()[0].1;
    assert_eq!(
        scene.apply(Intent::Set {
            cell: ABOVE,
            state: marker
        }),
        Err(Rejected::InvalidInput)
    );
    scene.apply(set).unwrap();
    let mut broken = scene.clone();
    broken.0.insert(ABOVE, state(block::STONE));
    assert_eq!(broken.apply(set), Err(Rejected::InvalidStructure));
    broken.0.insert(BASE, marker);
    assert_eq!(
        broken.apply(set),
        Err(Rejected::Read(ReadError::Unavailable))
    );
    scene
        .apply(Intent::Set {
            cell: ABOVE,
            state: state(block::DIRT),
        })
        .unwrap();
    assert_eq!(scene.0[&BASE], StateId::AIR);
    assert_eq!(scene.0[&ABOVE], state(block::DIRT));
}

#[test]
fn rotating_a_wide_object_releases_only_its_own_members() {
    let root = [-1, 15, -1];
    let east = [0, 15, -1];
    let south = [-1, 15, 0];
    let bench = state(block::BENCH);
    let set = |state| Intent::Set { cell: root, state };
    let mut scene = Scene(BTreeMap::from([(root, StateId::AIR), (east, StateId::AIR)]));
    scene.apply(set(bench)).unwrap();
    let rotated = bench.with_facing(Facing::East).unwrap();
    assert_eq!(
        scene.apply(set(rotated)),
        Err(Rejected::Read(ReadError::Unavailable))
    );
    scene.0.insert(south, state(block::STONE));
    assert_eq!(scene.apply(set(rotated)), Err(Rejected::Blocked));
    assert_eq!(scene.0[&east].member_offset(), Some([1, 0, 0]));
    scene.0.insert(south, StateId::AIR);
    assert_eq!(scene.apply(set(rotated)).unwrap().len(), 3);
    assert_eq!(scene.0[&east], StateId::AIR);
    assert_eq!(scene.0[&south].member_offset(), Some([0, 0, 1]));
    scene.0.insert(east, bench.members()[0].1);
    assert_eq!(
        scene.apply(Intent::Remove {
            cell: east,
            expected: Object {
                root,
                state: rotated
            }
        }),
        Err(Rejected::InvalidStructure)
    );
    scene.0.remove(&root);
    assert_eq!(
        scene.apply(Intent::Remove {
            cell: south,
            expected: Object {
                root,
                state: rotated
            }
        }),
        Err(Rejected::Read(ReadError::Unavailable))
    );
}

#[test]
fn replacing_the_top_with_an_identical_root_invalidates_the_old_hit() {
    let door = state(block::DOOR);
    let mut scene = Scene(BTreeMap::from([
        (BASE, StateId::AIR),
        (ABOVE, door),
        ([0, 17, 0], door.members()[0].1),
    ]));
    let mut click = place(door, UP, state(block::STONE));
    let Intent::Place { hit, .. } = &mut click else {
        unreachable!()
    };
    hit.cell = ABOVE;
    let remove = Intent::Remove {
        cell: ABOVE,
        expected: hit.object,
    };
    assert_eq!(scene.apply(click), Err(Rejected::StaleHit));
    assert_eq!(scene.apply(remove), Err(Rejected::StaleHit));
    assert_eq!(scene.0[&ABOVE], door);
}
