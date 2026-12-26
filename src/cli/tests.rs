use super::*;

fn parse(args: &[&str]) -> Result<Request, String> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    super::parse(&args)
}

fn open(world: Option<&str>, overrides: Overrides) -> Open {
    Open {
        world: world.map(str::to_owned),
        overrides,
    }
}

#[test]
fn bare_invocation_opens_frontend_and_play_stays_direct() {
    assert_eq!(parse(&[]).unwrap(), Request::Menu { runtime_log: false });
    assert_eq!(
        parse(&["play"]).unwrap(),
        Request::Play {
            open: Open::default(),
            runtime_log: false,
            metrics: false
        }
    );
    let open = open(None, Overrides::default());
    let (spec, kind) = resolve(&open).unwrap();
    let launch = build(&open, spec, kind, LaunchMode::Play, false);
    assert_eq!(launch.map, None, "没有指定来源时交给 settings.json");
}

#[test]
fn play_and_preview_accept_world_parameters() {
    let parsed = parse(&["play", "--seed", "999", "--algorithm", "generation-lod"]).unwrap();
    assert_eq!(
        parsed,
        Request::Play {
            open: open(
                None,
                Overrides {
                    seed: Seed::Fixed(999),
                    algorithm: Some(Algorithm::GenerationLod),
                    ..Default::default()
                }
            ),
            runtime_log: false,
            metrics: false,
        }
    );
    let parsed = parse(&[
        "preview",
        "hills",
        "--size",
        "10x",
        "--generation-step",
        "1",
    ])
    .unwrap();
    assert_eq!(
        parsed,
        Request::Preview {
            open: open(
                Some("hills"),
                Overrides {
                    size: Some(Size::parse("10x").unwrap()),
                    generation_step: Some(ColumnStep::Exact),
                    ..Default::default()
                }
            ),
            runtime_log: false,
            metrics: false,
        }
    );
    let parsed = parse(&["preview", "--seed", "random", "--map", "none"]).unwrap();
    let Request::Preview { open: request, .. } = parsed else {
        panic!("expected preview");
    };
    assert_eq!(request.overrides.seed, Seed::Random);
    assert_eq!(request.overrides.map, Map::None);
}

#[test]
fn height_override_parses_and_builds_launch() {
    let parsed = parse(&["play", "--height", "2048"]).unwrap();
    let Request::Play { open: request, .. } = parsed else {
        panic!("expected play");
    };
    assert_eq!(request.overrides.height, Some(2048));
    let (spec, kind) = resolve(&request).unwrap();
    assert_eq!(spec.height, 2048);
    let launch = build(&request, spec, kind, LaunchMode::Play, false);
    assert_eq!(launch.height, 2048);
    assert!(parse(&["play", "--height", "500"]).is_err());
    assert!(parse(&["new", "hills", "--height", "4096"]).is_err());
}

#[test]
fn new_and_set_persist_world_parameters() {
    let parsed = parse(&[
        "new",
        "hills",
        "--seed",
        "42",
        "--algorithm",
        "generation-lod",
        "--mode",
        "preview",
        "--size",
        "4x",
        "--generation-step",
        "2",
        "--force",
    ])
    .unwrap();
    assert_eq!(
        parsed,
        Request::New(Edit {
            name: "hills".into(),
            overrides: Overrides {
                seed: Seed::Fixed(42),
                algorithm: Some(Algorithm::GenerationLod),
                mode: Some(WorldMode::Preview),
                size: Some(Size::parse("4x").unwrap()),
                generation_step: Some(ColumnStep::Two),
                ..Default::default()
            },
            force: true,
        })
    );
    assert_eq!(
        parse(&["set", "hills", "--mode", "preview"]).unwrap(),
        Request::Set(Edit {
            name: "hills".into(),
            overrides: Overrides {
                mode: Some(WorldMode::Preview),
                ..Default::default()
            },
            force: false,
        })
    );
    assert!(parse(&["new"]).is_err());
    assert!(parse(&["new", "a", "b"]).is_err());
}

#[test]
fn biome_override_parses_persists_and_builds_launch() {
    let parsed = parse(&["play", "--biome", "steppe"]).unwrap();
    let Request::Play { open, .. } = parsed else {
        panic!("expected play");
    };
    assert_eq!(open.overrides.biome, BiomeChoice::Forced(Biome::Steppe));
    let (spec, kind) = resolve(&open).unwrap();
    assert_eq!(spec.biome, Some(Biome::Steppe));
    let launch = build(&open, spec, kind, LaunchMode::Play, false);
    assert_eq!(launch.biome, BiomeOverride::Force(Biome::Steppe));

    let parsed = parse(&["play", "--biome", "none"]).unwrap();
    let Request::Play { open, .. } = parsed else {
        panic!("expected play");
    };
    let (spec, kind) = resolve(&open).unwrap();
    let launch = build(&open, spec, kind, LaunchMode::Play, false);
    assert_eq!(launch.biome, BiomeOverride::Clear);

    let parsed = parse(&["set", "hills", "--biome", "none"]).unwrap();
    let Request::Set(edit) = parsed else {
        panic!("expected set");
    };
    assert_eq!(edit.overrides.biome, BiomeChoice::Auto);
    let mut spec = WorldSpec {
        biome: Some(Biome::Steppe),
        ..Default::default()
    };
    edit.overrides.apply(&mut spec);
    assert_eq!(spec.biome, None);

    assert!(parse(&["play", "--biome", "swamp"]).is_err());
}

#[test]
fn export_requires_rerun_and_accepts_output() {
    let parsed = parse(&[
        "export",
        "rerun",
        "hills",
        "--output",
        "hills.rrd",
        "--export-step",
        "8",
    ])
    .unwrap();
    assert_eq!(
        parsed,
        Request::Export {
            open: open(Some("hills"), Overrides::default()),
            output: Some(PathBuf::from("hills.rrd")),
            step: Some(8),
        }
    );
    assert!(parse(&["export"]).is_err());
    assert!(parse(&["export", "gltf"]).is_err());
    assert!(parse(&["export", "rerun", "--export-step", "17"]).is_err());
}

#[test]
fn roster_accepts_optional_output_and_rejects_world_arguments() {
    assert_eq!(
        parse(&["roster"]).unwrap(),
        Request::Roster { output: None }
    );
    assert_eq!(
        parse(&["roster", "--output", "custom/materials.sqlite"]).unwrap(),
        Request::Roster {
            output: Some(PathBuf::from("custom/materials.sqlite"))
        }
    );
    assert!(parse(&["roster", "hills"]).is_err());
    assert!(parse(&["roster", "--seed", "42"]).is_err());
    assert!(parse(&["roster", "--metrics"]).is_err());
}

#[test]
fn options_are_rejected_in_the_wrong_command() {
    assert!(parse(&["new", "hills", "--metrics"]).is_err());
    assert!(parse(&["play", "--mode", "preview"]).is_err());
    assert!(parse(&["play", "--output", "x.rrd"]).is_err());
    assert!(parse(&["open", "--mode", "play"]).is_err());
    assert!(parse(&["list", "--metrics"]).is_err());
    assert!(parse(&["open"]).is_err());
    assert!(parse(&["show"]).is_err());
}

#[test]
fn old_flag_only_style_points_at_the_new_commands() {
    let err = parse(&["--seed", "999"]).unwrap_err();
    assert!(err.contains("未知参数") && err.contains("minecraft play --seed"));
    let err = parse(&["--preview"]).unwrap_err();
    assert!(err.contains("minecraft preview"));
    let err = parse(&["--rerun"]).unwrap_err();
    assert!(err.contains("minecraft export rerun"));
    assert!(parse(&["--map", "natural"]).is_err());
    assert!(parse(&["fly"]).unwrap_err().contains("未知命令"));
    assert!(parse(&["--metrics=1"]).is_err());
}

#[test]
fn help_covers_every_command() {
    assert!(overview().contains("minecraft preview"));
    for command in COMMANDS {
        let text = help(Some(command)).unwrap();
        assert!(text.contains(command), "{command}");
    }
    assert!(help(Some("fly")).is_err());
    assert_eq!(parse(&["--help"]).unwrap(), Request::Help(None));
    assert_eq!(
        parse(&["play", "--help"]).unwrap(),
        Request::Help(Some("play".into()))
    );
    assert_eq!(
        parse(&["preview", "hills", "--help"]).unwrap(),
        Request::Help(Some("preview".into()))
    );
    assert!(parse(&["help", "a", "b"]).is_err());
}

#[test]
fn bake_parses_precision_overrides() {
    let parsed = parse(&["bake", "hills", "--detail", "8", "--distance", "64"]).unwrap();
    assert_eq!(
        parsed,
        Request::Bake {
            open: open(Some("hills"), Overrides::default()),
            detail: Some(8),
            distance: Some(64),
        }
    );
    assert!(parse(&["bake"]).is_err());
    assert!(parse(&["bake", "hills", "--detail", "0"]).is_err());
    assert!(parse(&["bake", "hills", "--distance", "1"]).is_err());
    assert!(parse(&["play", "--detail", "8"]).is_err());
    assert!(parse(&["bake", "hills", "--time", "noon"]).is_err());
}

#[test]
fn capture_parses_headless_options() {
    let parsed = parse(&[
        "capture",
        "hills",
        "--mode",
        "preview",
        "--camera",
        "-10,80,-5,45,-20",
        "--wait",
        "1.5",
        "--resolution",
        "1920x1080",
        "--output",
        "shot.png",
        "--no-post",
        "--converge",
    ])
    .unwrap();
    assert_eq!(
        parsed,
        Request::Capture {
            open: open(
                Some("hills"),
                Overrides {
                    mode: Some(WorldMode::Preview),
                    ..Default::default()
                }
            ),
            output: PathBuf::from("shot.png"),
            wait: 1.5,
            time: None,
            resolution: (1920, 1080),
            camera: Some(CameraSpec {
                position: [-10.0, 80.0, -5.0],
                yaw_degrees: 45.0,
                pitch_degrees: -20.0,
            }),
            post: false,
            converge: true,
            converge_frame: false,
            flight_x: None,
        }
    );

    let parsed = parse(&["capture"]).unwrap();
    let Request::Capture {
        output,
        wait,
        resolution,
        camera,
        post,
        converge,
        ..
    } = parsed
    else {
        panic!("expected capture");
    };
    assert_eq!(
        (output, wait, resolution, camera, post, converge),
        (
            PathBuf::from("captures/capture.png"),
            2.0,
            (1280, 720),
            None,
            true,
            false
        )
    );
    assert!(parse(&["capture", "--resolution", "0x720"]).is_err());
    assert!(parse(&["capture", "--camera", "1,2,3"]).is_err());
    assert!(parse(&["play", "--camera", "1,2,3,4,5"]).is_err());
    assert!(parse(&["play", "--flight-x", "1"]).is_err());
    assert!(parse(&["capture", "--flight-x", "0"]).is_err());
    assert!(matches!(
        parse(&["capture", "--flight-x", "60"]),
        Ok(Request::Capture {
            flight_x: Some(60),
            ..
        })
    ));
    assert!(parse(&["play", "--wait", "1"]).is_err());
    assert!(parse(&["play", "--time", "noon"]).is_err());
    assert!(parse(&["capture", "--time", "86400"]).is_err());
    let Request::Capture { time, .. } = parse(&["capture", "--time", "noon"]).unwrap() else {
        panic!("expected capture");
    };
    assert_eq!(time, Some(crate::render::time_at_elevation(90.0, true)));
    assert!(parse(&["capture", "--metrics"]).is_err());
    assert!(parse(&["play", "--converge"]).is_err());
    assert!(parse(&["play", "--converge-frame"]).is_err());
    assert!(parse(&["capture", "--converge", "--converge-frame"]).is_err());
    assert!(matches!(
        parse(&["capture", "--converge-frame"]),
        Ok(Request::Capture {
            converge_frame: true,
            converge: false,
            ..
        })
    ));
}

#[test]
fn scene_preview_flag_infers_the_default_open_mode() {
    let mut spec = WorldSpec::default();
    spec.map = Some("grass-parallax".into());
    let kind = spec.map_kind().unwrap();
    assert_eq!(WorldSpec::default_mode(&kind), WorldMode::Preview);
    assert_eq!(WorldSpec::default_mode(&MapKind::Natural), WorldMode::Play);
}

#[test]
fn previewing_a_handmade_scene_keeps_exact_columns() {
    let request = open(
        None,
        Overrides {
            map: Map::Named("grass-parallax".into()),
            ..Default::default()
        },
    );
    let (spec, kind) = resolve(&request).unwrap();
    assert_eq!(
        preview_profile(&spec, &kind, &request).generation,
        ColumnStep::Exact
    );

    let coarse = open(
        None,
        Overrides {
            map: Map::Named("grass-parallax".into()),
            generation_step: Some(ColumnStep::Four),
            ..Default::default()
        },
    );
    let (spec, kind) = resolve(&coarse).unwrap();
    assert_eq!(
        preview_profile(&spec, &kind, &coarse).generation,
        ColumnStep::Four,
        "显式步长优先"
    );
}

#[test]
fn runtime_overrides_never_replace_saved_world_parameters() {
    let name = format!("cli-overrides-{}", std::process::id());
    let original = WorldSpec {
        seed: Some(123),
        ..WorldSpec::default()
    };
    let path = original.save(&name, false).unwrap();
    let before = std::fs::read(&path).unwrap();
    for command in ["play", "preview", "open"] {
        let request = parse(&[command, &name, "--seed", "random", "--height", "512"]).unwrap();
        let launch = run(request).unwrap().unwrap();
        assert!(launch.seed.is_some());
        assert_eq!(launch.height, 512);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    let request = parse(&[
        "bake",
        &name,
        "--seed",
        "random",
        "--height",
        "512",
        "--detail",
        "2",
        "--distance",
        "2",
    ])
    .unwrap();
    assert!(run(request).unwrap_err().contains("预生成范围无效"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn only_an_inherited_missing_seed_is_pinned_after_validation() {
    let name = format!("cli-pin-{}", std::process::id());
    let mut saved = WorldSpec::default();
    let path = saved.save(&name, false).unwrap();
    for seed in ["random", "42"] {
        let request = parse(&["play", &name, "--seed", seed]).unwrap();
        assert!(run(request).unwrap().unwrap().seed.is_some());
        assert_eq!(WorldSpec::load(&name).unwrap(), saved);
    }
    let invalid = parse(&["bake", &name, "--detail", "2", "--distance", "2"]).unwrap();
    assert!(run(invalid).is_err());
    assert_eq!(WorldSpec::load(&name).unwrap(), saved);
    let request = parse(&["preview", &name, "--height", "512"]).unwrap();
    let launch = run(request).unwrap().unwrap();
    assert!(launch.seed.is_some());
    saved.seed = launch.seed;
    assert_eq!(WorldSpec::load(&name).unwrap(), saved);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn storage_commands_require_named_world_and_explicit_snapshot_id() {
    for command in ["storage", "backup", "clear-cache", "restore"] {
        assert!(parse(&[command]).is_err());
        assert!(parse(&[command, "hills", "--seed", "1"]).is_err());
        assert!(help(Some(command)).unwrap().contains(command));
    }
    assert!(parse(&["restore", "hills", "--snapshot", "../old.sqlite"]).is_err());
    let id = "14-0123456789abcdef";
    assert_eq!(parse(&["restore", "hills", "--snapshot", id]).unwrap(),
        Request::Maintenance("hills".into(), Maintenance::Restore(id.into())));
}

#[test]
fn runtime_log_is_independent_of_metrics() {
    assert!(parse(&["--runtime-log"]).unwrap().runtime_log());
    assert!(!parse(&["play", "--metrics"]).unwrap().runtime_log());
    for mode in ["play", "preview", "open"] {
        assert!(parse(&[mode, "hills", "--runtime-log"]).unwrap().runtime_log());
    }
    let both = parse(&["play", "hills", "--runtime-log", "--metrics"]).unwrap();
    assert!(both.runtime_log());
    assert!(matches!(both, Request::Play { metrics: true, .. }));
    assert!(parse(&["capture", "--runtime-log"]).is_err());
    assert!(parse(&["new", "hills", "--runtime-log"]).is_err());
}
