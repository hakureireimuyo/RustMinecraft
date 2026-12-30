use super::*;
use crate::cli::{cmd_capture, cmd_inspect};
use mc_view::{Input, KeyCode, Panel};

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn both_endpoints_miss_the_wall_but_the_cast_finds_first_contact() {
    let record = Record::run(WALL).unwrap();
    assert_eq!((record.at(0.0), record.at(1.0)), ("clear", "clear"));
    assert_eq!(record.interval, Some((0.25, 0.75)));
    let hit = record.hit.unwrap();
    assert_eq!(hit.time_of_impact, 0.25);
    assert_eq!(WALL.center(hit.time_of_impact).x, -0.25);
    assert_eq!(record.at(hit.time_of_impact), "touch");
    assert!(record.agrees());
    let empty = Record::run(Sweep { block: AIR, ..WALL }).unwrap();
    assert!(empty.hit.is_none() && empty.interval.is_none());
}

#[test]
fn fixed_cases_and_contact_without_penetration() {
    check().unwrap();
    let (mut session, _) = parse(&args("--case graze --at 0.5")).unwrap();
    assert_eq!(session.record.at(session.t), "touch");
    session.input(Input::Key(KeyCode::ArrowUp, false)).unwrap();
    assert_eq!(session.record.at(session.t), "clear");
    assert!(session.record.hit.is_none());
    session
        .input(Input::Key(KeyCode::ArrowDown, false))
        .unwrap();
    session
        .input(Input::Key(KeyCode::ArrowDown, false))
        .unwrap();
    assert_eq!(session.record.at(session.t), "overlap");
}

#[test]
fn negative_motion_parallel_axes_and_contact_at_the_last_instant() {
    for (flags, t, normal) in [
        ("--start 2,8.5,0.5 --delta -3,0,0", 0.25, Vector::X),
        ("--start 0.5,10,0.5 --delta 0,-3,0", 0.25, Vector::Y),
        ("--start 0.5,8.5,-1 --delta 0,0,3", 0.25, -Vector::Z),
        ("--delta 0.75,0,0", 1.0, -Vector::X),
    ] {
        let (session, _) = parse(&args(flags)).unwrap();
        let hit = session.record.hit.unwrap();
        assert_eq!(hit.time_of_impact, t);
        assert_eq!(hit.normal2, normal);
        assert!(session.record.agrees());
    }
}

#[test]
fn a_missed_hit_or_nonconvergence_cannot_pass_by_using_the_reference() {
    let mut record = Record::run(WALL).unwrap();
    record.hit.as_mut().unwrap().status = ShapeCastStatus::Failed;
    assert!(!record.agrees());
    record.hit = None;
    assert!(!record.agrees());
    assert_eq!(record.interval, Some((0.25, 0.75)));
}

#[test]
fn seeking_and_playback_do_not_replace_the_measurement() {
    let (mut session, _) = parse(&args("--start -1,8.5,0.5 --case gap")).unwrap();
    assert!(!session.tick(5.0));
    session.input(Input::Key(KeyCode::KeyH, false)).unwrap();
    assert_eq!(session.t, 0.25);
    session.input(Input::Key(KeyCode::Space, false)).unwrap();
    session.tick(1.0);
    assert_eq!(session.t, 0.5);
    assert_eq!(session.record.at(session.t), "overlap");
    session.tick(5.0);
    assert_eq!(session.t, 1.0);
    assert!(!session.tick(1.0));
    assert_eq!(session.record.hit.unwrap().time_of_impact, 0.25);
    let command = args(&session.replay());
    assert_eq!(&command[..2], ["collision", "inspect"]);
    assert_eq!(cmd_inspect(&command[2..]).unwrap(), session.report());
    session.input(Input::Key(KeyCode::KeyR, false)).unwrap();
    assert!(session.record.hit.is_none());
    session.input(Input::Key(KeyCode::Tab, true)).unwrap();
    assert_eq!(session.name(), "graze");
}

#[test]
fn invalid_inputs_do_not_become_clear_results() {
    for input in [
        "--at NaN",
        "--at 1.01",
        "--case unknown",
        "--side 0",
        "--start 1,2",
        "--delta 0,0,0",
        "--delta 1,2,3,4",
        "--delta inf,0,1",
        "--start 0,0,1025",
        "--at",
        "--seed 42",
    ] {
        assert!(parse(&args(input)).is_err(), "{input}");
    }
    assert!(crate::cli::run(&args("check --case empty")).is_err());
    assert!(
        crate::cli::run(&args("inspect collision --case wall"))
            .unwrap_err()
            .contains("collision inspect")
    );
}

#[test]
fn capture_and_interactive_panel_share_the_same_pixels() {
    let png = std::env::temp_dir().join(format!("collision-{}.png", std::process::id()));
    let mut input = args("--case graze --at 0.5 --width 640 --height 420 --output");
    input.push(png.to_string_lossy().into_owned());
    cmd_capture(&input).unwrap();
    let image = image::open(&png).unwrap().into_rgba8();
    std::fs::remove_file(png).unwrap();
    let (panel, _) = parse(&input).unwrap();
    assert_eq!(image.dimensions(), (640, 420));
    assert!(image.into_raw() == panel.draw(640, 420));
}
