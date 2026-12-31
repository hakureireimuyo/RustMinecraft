use crate::experiment::{Case, END, Inputs, REMOTE, ROOTS, Record, START, Scope, Zone};
use activity_core::ChunkPos;
use std::collections::HashSet;

// Fixed controls only: inclusive half-width of each row from the center out.
// Check empty chunks too, without reusing Area::contains to build the oracle.
fn verify_scope(scope: &Scope, step: u16) -> Result<(), String> {
    let i = scope.inputs;
    for (label, actual, widths) in [
        ("full", &scope.full, &[6, 5, 5, 5, 4, 3, 0][..]),
        ("selected", &scope.selected, &[4, 3, 3, 2, 0][..]),
    ] {
        let mut want = HashSet::from_iter(i.pin.then_some(REMOTE));
        for (row, &half) in widths.iter().enumerate() {
            for z in [i.player.z - row as i32, i.player.z + row as i32] {
                for x in i.player.x - half..=i.player.x + half {
                    want.insert(ChunkPos::new(x, z));
                }
            }
        }
        if let Some(pos) = want.symmetric_difference(actual).min_by_key(|p| (p.z, p.x)) {
            return Err(format!(
                "step={step} {label} pos={pos:?} inputs={i:?} expected={} actual={}",
                want.contains(pos),
                actual.contains(pos)
            ));
        }
    }
    Ok(())
}

// Hand-counted intervals; never ask the selector or a second furnace to
// predict whether this furnace should have been scheduled.
fn expected(case: Case, step: u16) -> [(Zone, u16); 3] {
    use Zone::*;
    let n = step - START;
    match case {
        Case::Range(_) => [(Update, n), (Update, n), (FullOnly, 0)],
        Case::Trip => match n {
            0..=20 => [(Update, n), (Update, n), (FullOnly, 0)],
            21..=40 => [(Outside, 20), (Update, n), (Outside, 0)],
            41..=60 => [(FullOnly, 20), (Outside, 40), (Update, n - 40)],
            61..=80 => [(FullOnly, 20), (Waiting, 40), (Update, n - 40)],
            _ => [(FullOnly, 20), (Update, n - 40), (Update, n - 40)],
        },
    }
}

fn verify(record: &Record) -> Result<(), String> {
    for step in START..=END {
        let sample = record.at(step);
        let scope = &sample.scope;
        for (i, (zone, ticks)) in expected(record.case, step).into_iter().enumerate() {
            let (name, pos) = ROOTS[i];
            let m = sample.machines[i];
            let (slots, cook, burn) = match ticks {
                0 => ([1, 1, 0], 0, 0),
                1..=99 => ([1, 0, 0], ticks, 200 - ticks),
                _ => ([0, 0, 1], 0, 200 - ticks),
            };
            let actual = (
                scope.zone(pos),
                scope.selected.contains(&pos),
                m.ticks,
                m.advanced,
                m.slots(),
                m.furnace.cook(),
                m.furnace.burn(),
            );
            let want = (
                zone,
                matches!(zone, Zone::Update | Zone::Waiting),
                ticks,
                step != START && zone == Zone::Update,
                slots,
                cook,
                burn,
            );
            if actual != want {
                return Err(format!(
                    "{:?} step={step} furnace={name} pos={pos:?} inputs={:?} \
                     (zone,selected,ticks,advanced,slots,cook,burn) expected={want:?} actual={actual:?}",
                    record.case, scope.inputs
                ));
            }
        }
        if step == START || record.at(step - 1).scope.inputs != scope.inputs {
            verify_scope(scope, step)?;
        }
    }
    Ok(())
}

pub fn run() -> Result<(), String> {
    verify(&Record::run(Case::Range(Inputs::default())))?;
    println!("PASS range: A/B first glass at 1100; C full only, 0 ticks");
    verify(&Record::run(Case::Trip))?;
    println!(
        "PASS trip: B overlap once, off 1041..1060, waiting 1061..1080; B/C first glass at 1140"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_controls_match_each_step() {
        run().unwrap();
    }

    #[test]
    fn unexpected_activation_reports_the_first_difference() {
        let record = Record::run(Case::Range(Inputs {
            radius: 5,
            ..Inputs::default()
        }));
        let err = verify(&record).unwrap_err();
        assert!(err.contains("step=1000 furnace=C"), "{err}");
    }

    #[test]
    fn an_extra_ring_is_detected_even_if_all_three_furnaces_agree() {
        let record = Record::run(Case::Range(Inputs {
            full_radius: 7,
            ..Inputs::default()
        }));
        let err = verify(&record).unwrap_err();
        assert!(err.contains("step=1000 full pos="), "{err}");
    }
}
