use crate::experiment::{Case, END, Inputs, OUTER, REMOTE, Record, START, Zone};
use crate::{Session, parse, run};
use mc_view::{Input, KeyCode, Panel};
use std::time::Duration;

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn replay_preserves_all_inputs_and_step() {
    for cmd in [
        "inspect --case trip --step 1061",
        "inspect --player -8,3 --full-radius 10 --radius 0 --pin off --ready off --step 1200",
    ] {
        let (session, _) = parse("inspect", &args(cmd)[1..]).unwrap();
        let replay = args(&session.replay());
        let (other, _) = parse(&replay[1], &replay[2..]).unwrap();
        assert_eq!(other.record.case, session.record.case);
        assert_eq!(other.report(), session.report());
    }
}

#[test]
fn reject_invalid_or_unreplayable_inputs() {
    for cmd in [
        "check --step 1001",
        "inspect --radius 11",
        "view --step 999",
        "view --step 1201",
        "capture --player -9,0",
        "capture --player 0",
        "inspect --ready yes",
        "inspect --pin off --case trip",
        "inspect --case trip --full-radius 4",
        "inspect --step --radius 1",
        "view --output unused.png",
    ] {
        assert!(run(&args(cmd)).is_err(), "{cmd}");
    }
}

#[test]
fn larger_full_disk_does_not_start_an_outer_furnace() {
    for (full_radius, zone) in [
        (4, Zone::Outside),
        (5, Zone::FullOnly),
        (10, Zone::FullOnly),
    ] {
        let record = Record::run(Case::Range(Inputs {
            full_radius,
            ..Inputs::default()
        }));
        let end = record.at(END);
        assert_eq!(end.scope.zone(OUTER), zone);
        assert_eq!(end.machines[2].ticks, 0);
        assert_eq!(end.machines[0].ticks, END - START);
    }
}

#[test]
fn a_pending_request_is_not_permission_to_advance_or_catch_up() {
    let record = Record::run(Case::Trip);
    let paused = record.at(1040).machines[1];
    for step in 1041..=1080 {
        let sample = record.at(step);
        assert_eq!(sample.scope.selected.contains(&REMOTE), step >= 1061);
        assert_eq!(sample.machines[1].furnace, paused.furnace);
        assert!(!sample.machines[1].advanced);
    }
    assert_eq!(
        record.at(1081).machines[1].furnace,
        paused.furnace.advance(1)
    );
}

#[test]
fn playback_seeks_only_the_record_and_stops_at_the_end() {
    let mut session = Session::new(Case::Trip, START);
    for fps in [1, 30, 144] {
        session.key(KeyCode::Home, false);
        session.key(KeyCode::Space, false);
        let mut last = Duration::ZERO;
        for frame in 1..=fps * 5 {
            let now = Duration::from_secs_f64(frame as f64 / fps as f64);
            session.play(now - last);
            last = now;
        }
        assert_eq!(session.step, 1100);
        assert_eq!(session.sample().machines[1].ticks, 60);
        session.play(Duration::from_secs(30));
        assert_eq!(session.step, END);
        assert!(!session.playing);
    }
}

#[test]
fn drawing_is_repeatable_and_new_conditions_recompute_from_the_start() {
    let mut s = Session::new(Case::Range(Inputs::default()), 1100);
    let first = s.draw(640, 420);
    assert_eq!(first.len(), 640 * 420 * 4);
    s.input(Input::Scroll(-1.0)).unwrap();
    assert_eq!(s.sample().machines[1].furnace.cook(), 99);
    s.input(Input::Key(KeyCode::ArrowRight, false)).unwrap();
    assert!(first == s.draw(640, 420));
    s.input(Input::Key(KeyCode::KeyM, false)).unwrap();
    assert_eq!(s.step, 1100);
    assert_eq!(s.sample().machines[1].ticks, 0);
    assert!(first != s.draw(640, 420));
    s.key(KeyCode::KeyM, false);
    assert!(first == s.draw(640, 420));
    let extreme = args("--player 8,-8 --full-radius 10");
    let (far, _) = parse("capture", &extreme).unwrap();
    assert_eq!(far.draw(640, 420).len(), first.len());
}
