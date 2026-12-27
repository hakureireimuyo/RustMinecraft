use mc_simulation::{Bag, COOK_STEPS, FUEL_STEPS, FixedStep, Furnace, Item, Slot, Stack, Transfer};
use std::time::Duration;

fn stack(item: Item, count: u8) -> Stack {
    Stack::new(item, count).unwrap()
}

fn loaded(sand: u8, wood: u8) -> Furnace {
    let bag = Bag::default()
        .insert(stack(Item::Sand, sand))
        .unwrap()
        .insert(stack(Item::JungleLog, wood))
        .unwrap();
    let (f, bag) = Furnace::default()
        .transfer(
            bag,
            Transfer::Deposit {
                index: 0,
                count: sand,
            },
        )
        .unwrap();
    let (f, bag) = f
        .transfer(
            bag,
            Transfer::Deposit {
                index: 1,
                count: wood,
            },
        )
        .unwrap();
    assert_eq!(bag, Bag::default());
    f
}

#[test]
fn integer_time_replays_identically_at_30_and_144_fps() {
    let start = loaded(4, 2);
    let expected = start.advance(243);
    assert_eq!(expected.burn(), 157);
    assert_eq!(expected.cook(), 43);
    assert_eq!(expected.stack(Slot::Output), Some(stack(Item::Glass, 2)));
    for fps in [20, 30, 144] {
        let mut clock = FixedStep::default();
        let mut f = start;
        let mut previous = Duration::ZERO;
        for frame in 1..=12 * fps {
            let now = Duration::from_nanos(frame * 1_000_000_000 / fps);
            f = f.advance(clock.advance(now - previous));
            previous = now;
        }
        assert_eq!(clock.advance(Duration::from_millis(49)), 0);
        assert_eq!(
            f.advance(clock.advance(Duration::from_millis(101))),
            expected
        );
    }
    assert_eq!(start.advance(u64::MAX), start.advance(400));
}

#[test]
fn ignition_output_and_idle_fuel_are_exact() {
    let f = loaded(1, 2);
    assert_eq!(f.advance(0), f);
    let hot = f.advance(1);
    assert_eq!(hot.burn(), FUEL_STEPS - 1);
    assert_eq!(hot.stack(Slot::Fuel), Some(stack(Item::JungleLog, 1)));
    let done = f.advance(u64::from(COOK_STEPS));
    assert_eq!(done.stack(Slot::Input), None);
    assert_eq!(done.stack(Slot::Output), Some(stack(Item::Glass, 1)));
    let cold = done.advance(10_000);
    assert_eq!(cold.burn(), 0);
    assert_eq!(cold.stack(Slot::Fuel), hot.stack(Slot::Fuel));
    assert!(!cold.working());
    let (empty, bag) = hot
        .transfer(
            Bag::default(),
            Transfer::Withdraw {
                slot: Slot::Input,
                count: 1,
            },
        )
        .unwrap();
    assert_eq!(empty.cook(), 0);
    assert_eq!(empty.advance(999).stack(Slot::Output), None);
    assert_eq!(bag.slots()[0], Some(stack(Item::Sand, 1)));
}

#[test]
fn capacity_and_slot_rules_prevent_loss_or_duplication() {
    for n in [0, 65, 255] {
        assert!(Stack::new(Item::Glass, n).is_err());
    }
    let full = Bag::from_slots([Some(stack(Item::Glass, 64)); 9]);
    let f = loaded(64, 64).advance(u64::MAX);
    assert_eq!(f.stack(Slot::Output), Some(stack(Item::Glass, 64)));
    assert_eq!(f.stack(Slot::Fuel), Some(stack(Item::JungleLog, 32)));
    assert!(f.recover(full).is_err());
    assert!(
        f.transfer(
            full,
            Transfer::Withdraw {
                slot: Slot::Output,
                count: 1
            }
        )
        .is_err()
    );
    assert!(
        f.transfer(full, Transfer::Deposit { index: 0, count: 1 })
            .is_err()
    );
    let bag = Bag::default().insert(stack(Item::Sand, 5)).unwrap();
    let (blocked, bag) = f
        .transfer(bag, Transfer::Deposit { index: 0, count: 5 })
        .unwrap();
    assert_eq!(blocked.advance(1), blocked);
    assert!(
        blocked
            .transfer(bag, Transfer::Deposit { index: 9, count: 1 })
            .is_err()
    );
    let (f, bag) = blocked
        .transfer(
            bag,
            Transfer::Withdraw {
                slot: Slot::Output,
                count: 2,
            },
        )
        .unwrap();
    assert_eq!(bag.slots()[0], Some(stack(Item::Glass, 2)));
    assert_eq!(
        f.advance(200).stack(Slot::Output),
        blocked.stack(Slot::Output)
    );
    let split = bag.insert(stack(Item::Glass, 64)).unwrap();
    assert_eq!(split.slots()[0], Some(stack(Item::Glass, 64)));
    assert_eq!(split.slots()[1], Some(stack(Item::Glass, 2)));
}
