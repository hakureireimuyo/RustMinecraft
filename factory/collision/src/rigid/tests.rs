use super::*;
use crate::cli::{cmd_capture, cmd_inspect};
use mc_view::{Input, KeyCode::*, Panel};

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn replay_controls_and_camera_never_replace_the_history() {
    let (mut p, _) = parse(&args("--case upper")).unwrap();
    let frames = p.record.frames.as_ptr();
    assert!(!p.tick(1.0));
    p.input(Input::Key(KeyH, false)).unwrap();
    let hit = p.step;
    let contact = &p.record.frames[hit].contacts[0];
    assert_eq!(p.record.parts[contact.to].name, "box");
    assert!(contact.normal.distance(Vector::X) < 1e-5);
    assert!(contact.point.distance(Vector::new(-0.5, 0.5, 0.0)) < 2.0 / HZ as f32);
    let report = p.report();
    p.input(Input::Key(ArrowLeft, false)).unwrap();
    assert_eq!(p.step, hit - 1);
    assert_eq!(p.record.frames[p.step].impulse(), 0.0);
    p.input(Input::Key(ArrowRight, false)).unwrap();
    assert_eq!(p.report(), report);
    let original = p.draw(640, 420);
    p.input(Input::Cursor {
        width: 640,
        height: 420,
        x: 70.0,
        y: 60.0,
        drag: Some((32.0, 24.0)),
    })
    .unwrap();
    p.input(Input::Scroll(1.0)).unwrap();
    p.input(Input::Key(KeyF, false)).unwrap();
    assert!(p.draw(640, 420) != original);
    let replay = args(p.report().lines().nth(1).unwrap());
    assert_eq!(cmd_inspect(&replay[3..]).unwrap(), p.report());
    p.input(Input::Key(Space, true)).unwrap();
    assert!(p.tick(1.0));
    assert_eq!(p.step, 0);
    assert!(!p.tick(1.0));
    p.input(Input::Key(KeyR, false)).unwrap();
    p.input(Input::Key(KeyH, false)).unwrap();
    assert_eq!(p.record.frames.as_ptr(), frames);
    assert_eq!(p.report(), report);
    assert!(p.draw(640, 420) == original);
}

#[test]
fn slow_motion_is_a_cursor_rate_not_a_physics_step() {
    let expected = Record::run(Experiment::Impact(-0.5)).unwrap();
    for fps in [1, 30, 144] {
        let (mut p, _) = parse(&args("--case lower")).unwrap();
        p.input(Input::Key(ArrowDown, false)).unwrap();
        p.input(Input::Key(Space, false)).unwrap();
        for _ in 0..fps {
            p.tick(1.0 / fps as f32);
        }
        assert_eq!(p.step, HZ / 2);
        p.input(Input::Key(Space, false)).unwrap();
        assert!(!p.tick(10.0));
        assert_eq!(p.record.frames, expected.frames);
    }
}

#[test]
fn capture_uses_the_window_pixels_and_explicit_camera() {
    let png = std::env::temp_dir().join(format!("rigid-{}.png", std::process::id()));
    let mut input =
        args("--step 31 --case upper --camera 35,15,4,0,0,0 --width 640 --height 420 --output");
    input.push(png.to_string_lossy().into_owned());
    cmd_capture(&input).unwrap();
    let image = image::open(&png).unwrap().into_rgba8();
    std::fs::remove_file(png).unwrap();
    assert!(image.into_raw() == parse(&input).unwrap().0.draw(640, 420));
}

#[test]
fn reject_invalid_steps_cameras_and_mixed_inputs() {
    for opts in [
        "--step -1",
        "--step 61",
        "--step 1.5",
        "--at 0.5",
        "--case wall",
        "--camera 0,90,2,0,0,0",
        "--camera 0,0,1,NaN,0,0",
        "--camera 0,0,1,0,0",
        "--camera 1,2,0,0,0,0",
        "--camera",
    ] {
        assert!(
            cmd_inspect(&args(&format!("--case spin {opts}"))).is_err(),
            "{opts}"
        );
    }
    assert!(cmd_inspect(&args("--case wall --step 1")).is_err());
}

#[test]
fn tab_loads_a_new_fixture_and_extreme_views_stay_in_bounds() {
    let (mut p, _) = parse(&args("--case arch --step 30")).unwrap();
    p.input(Input::Key(Tab, false)).unwrap();
    assert_eq!((p.name(), p.step), ("leg", 0));
    p.input(Input::Key(KeyH, false)).unwrap();
    assert!(p.report().contains("stone[0,0,0] -> leg-z"));
    p.input(Input::Key(Tab, true)).unwrap();
    assert_eq!((p.name(), p.step), ("arch", 0));
    for camera in ["0,0,0.5,0,0,0", "180,85,64,128,-128,128"] {
        let (p, _) = parse(&args(&format!("--case ccd --step 2 --camera {camera}"))).unwrap();
        assert_eq!(p.draw(640, 420).len(), 640 * 420 * 4);
    }
}

#[test]
fn voxel_replay_tracks_actual_history_and_cannot_advance_into_a_missing_section() {
    let (mut session, _) = parse(&args("--case voxel")).unwrap();
    session.input(Input::Key(KeyH, false)).unwrap();
    let hit = session.step;
    assert!(
        session
            .report()
            .contains("hit cell=[0, 16, 0] state=stone part=0")
    );
    let picture = session.draw(640, 420);
    session.input(Input::Key(ArrowLeft, false)).unwrap();
    assert_ne!(session.step, hit);
    assert!(session.draw(640, 420) != picture);
    session.input(Input::Key(ArrowRight, false)).unwrap();
    assert!(session.draw(640, 420) == picture);

    session.input(Input::Key(Tab, false)).unwrap();
    assert_eq!(session.name(), "voxel-open");
    assert!(session.record.first_impulse().is_none());
    session.input(Input::Key(Tab, false)).unwrap();
    assert_eq!(session.name(), "voxel-missing");
    session.input(Input::Key(Space, false)).unwrap();
    session.tick(2.0);
    assert_eq!(session.step, 59);
    assert_eq!(session.direction, 0);
    session.input(Input::Key(ArrowRight, false)).unwrap();
    assert!(
        session
            .report()
            .contains("not_ready pending_step=60 cell=[0, 16, 0] section=[0,1,0]")
    );
    assert!(cmd_inspect(&args("--case voxel-missing --step 60")).is_err());
    assert!(session.draw(640, 420) != picture);
}
