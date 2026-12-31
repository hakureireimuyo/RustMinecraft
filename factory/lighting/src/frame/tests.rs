use super::*;
use crate::layout::{Field, Layout, LocalLayout};
use mc_content::block;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn looks_replay_with_their_own_channels_and_validate_in_either_order() {
    use options::Look;
    for look in [Look::Native, Look::Lightmap, Look::Display, Look::Reference] {
        for &channel in look.channels() {
            let params = format!(
                "--channel {channel} --look {} --time 41400 --without local --without shadow --without post",
                look.name()
            );
            let opts = Options::parse(Command::View, &args(&params)).unwrap();
            assert_eq!(opts.look, look);
            assert_eq!(look.channels()[opts.channel], channel);
            let replay = format!("{} --channel {channel}", opts.replay());
            let saved = Options::parse(Command::Capture, &args(&replay)).unwrap();
            assert_eq!((saved.look, saved.channel), (look, opts.channel));
            assert_eq!(saved.local, LocalMode::Off);
            assert!(!saved.shadows && !saved.post);
            assert_eq!(saved.time, 41400.);
        }
    }
    for text in [
        "--look unknown",
        "--look native --channel ao",
        "--channel sky-level --look display",
        "--look reference --channel dda",
        "--look lightmap --channel transmission",
        "--local-layout linear --look reference",
        "--look lightmap --sun-layout brick",
        "--word-cache off --look lightmap",
        "--look reference --visibility-cache on",
        "--without sun-filter --look reference",
        "--look lightmap --without local-occlusion",
        "--look reference --without local-filter",
    ] {
        assert!(
            Options::parse(Command::Capture, &args(text)).is_err(),
            "{text}"
        );
    }
    for cmd in [Command::Inspect, Command::Bench] {
        assert!(Options::parse(cmd, &args("--look reference")).is_err());
    }
}

#[test]
fn overrides_replay_in_any_order_and_modes_do_not_silently_ignore_flags() {
    let opts = Options::parse(Command::Capture, &args(
        "--time 200 --scene walls --local-layout brick --sun-layout morton --without shadow --without post",
    )).unwrap();
    assert_eq!(opts.time, 200.);
    assert_eq!(opts.local_layout, LocalLayout::Column(Layout::Brick));
    assert_eq!(opts.sun_layout, Layout::Morton);
    assert!(!opts.shadows && !opts.post);
    assert_eq!(
        Options::parse(Command::Capture, &args(&opts.replay()))
            .unwrap()
            .replay(),
        opts.replay()
    );
    for (cmd, text) in [
        (Command::Inspect, "--sun-layout cube"),
        (Command::Inspect, "--word-cache auto"),
        (Command::Inspect, "--visibility-cache auto"),
        (Command::Inspect, "--visibility-cache on --precheck audit"),
        (Command::Inspect, "--visibility-cache on --path-tiles all"),
        (Command::Bench, "--visibility-cache on --compare words"),
        (Command::Inspect, "--compare cube"),
        (Command::Inspect, "--compare words --compare words"),
        (Command::Inspect, "--compare words --precheck audit"),
        (Command::Inspect, "--path-tiles 2 --compare words"),
        (Command::Bench, "--word-cache off --compare words"),
        (Command::Bench, "--compare words --local-layout linear"),
        (Command::Bench, "--compare words --without local"),
        (Command::View, "--compare words"),
        (Command::Capture, "--compare words"),
        (Command::Bench, "--channel shadow"),
        (Command::Bench, "--channel dda"),
        (Command::Bench, "--precheck audit"),
        (Command::Capture, "--precheck audit"),
        (Command::View, "--precheck audit"),
        (Command::Inspect, "--precheck skip"),
        (Command::Inspect, "--path-tiles 3"),
        (Command::Inspect, "--path-tiles 4 --path-tiles 8"),
        (Command::Inspect, "--precheck audit --path-tiles all"),
        (Command::Inspect, "--path-tiles all --precheck audit"),
        (Command::Inspect, "--path-tiles 4 --without local-filter"),
        (Command::Inspect, "--without local-occlusion --path-tiles 8"),
        (Command::Inspect, "--path-tiles 2 --without local"),
        (Command::Bench, "--path-tiles all"),
        (Command::Capture, "--path-tiles 4"),
        (Command::View, "--path-tiles 2"),
        (Command::Inspect, "--precheck audit --without local"),
        (Command::Inspect, "--without local-filter --precheck audit"),
        (
            Command::Inspect,
            "--precheck audit --without local-occlusion",
        ),
        (Command::Bench, "--samples 0"),
        (Command::Capture, "--scene unknown"),
        (Command::Inspect, "--time NaN"),
        (Command::Inspect, "--height 4097"),
        (Command::Inspect, "--case walls"),
        (Command::Inspect, "--without post"),
        (Command::Bench, "--without local --without local-filter"),
        (
            Command::View,
            "--without local-filter --without local-occlusion",
        ),
        (Command::View, "--output file.png"),
    ] {
        assert!(Options::parse(cmd, &args(text)).is_err(), "{text}");
    }
}

#[test]
fn word_variants_replay_and_only_repack_local_masks() {
    use crate::layout::WORD_VARIANTS;
    let opts = Options::preset("atrium");
    let fixture = Fixture::new(opts.scene);
    let baseline = Volumes::build(&fixture, &opts);
    let start = Field::Local.data_start();
    let end = start + Field::Local.words();
    for (label, layout, cache) in WORD_VARIANTS {
        let variant = opts.with_words(layout, cache);
        for cmd in [
            Command::Capture,
            Command::Inspect,
            Command::View,
            Command::Bench,
        ] {
            let replay = Options::parse(cmd, &args(&variant.replay())).unwrap();
            assert_eq!((replay.local_layout, replay.word_cache), (layout, cache));
            assert!(!replay.compare_words);
        }
        let v = Volumes::build(&fixture, &variant);
        assert_eq!(baseline.sun, v.sun);
        assert_eq!(baseline.local[..start], v.local[..start]);
        assert_eq!(baseline.local[end..], v.local[end..]);
        assert_eq!(baseline.local == v.local, matches!(label, "A" | "B"));
        assert!(v.path_tiles.is_empty() && v.summary.is_none());
        if label == "C" {
            for x in 0..112 {
                for y in 0..112 {
                    for z in 0..112 {
                        let mask = |v: &Volumes, layout: LocalLayout| {
                            let (word, shift) = layout.address([x, y, z]);
                            (v.local[start + word] >> shift) & 15
                        };
                        assert_eq!(mask(&baseline, opts.local_layout), mask(&v, layout));
                    }
                }
            }
        }
    }
    for cmd in [Command::Inspect, Command::Bench] {
        let opts = Options::parse(cmd, &args("--compare words --sun-layout brick")).unwrap();
        assert!(
            Options::parse(cmd, &args(&opts.replay()))
                .unwrap()
                .compare_words
        );
        assert_eq!(opts.sun_layout, Layout::Brick);
    }
}

#[test]
fn visibility_flag_replays_and_is_opt_in() {
    let opts = Options::parse(
        Command::Inspect,
        &["--visibility-cache".into(), "on".into()],
    )
    .unwrap();
    let args: Vec<_> = opts
        .replay()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    assert!(
        Options::parse(Command::Bench, &args)
            .unwrap()
            .visibility_cache
    );
    assert!(!Options::preset("walls").visibility_cache);
}

#[test]
fn audit_is_opt_in_and_independent_of_dda_layout() {
    let opts = Options::preset("walls");
    let v = Inputs::build(&opts).volumes;
    assert!(v.summary.is_none() && v.path_tiles.is_empty());
    let opts = Options::parse(Command::Inspect, &args("--scene walls --precheck audit")).unwrap();
    let mut other = Options::parse(Command::Inspect, &args(&opts.replay())).unwrap();
    assert_eq!(other.analysis, Analysis::Audit);
    other.local_layout = LocalLayout::Column(Layout::Morton);
    let a = Inputs::build(&opts).volumes;
    let b = Inputs::build(&other).volumes;
    assert!(a.local != b.local);
    assert!(a.path_tiles.is_empty());
    assert!(a.summary.unwrap().tiles == b.summary.unwrap().tiles);
}

#[test]
fn path_sizes_replay_and_only_allocate_requested_tiles() {
    for size in ["2", "4", "8", "all"] {
        let opts =
            Options::parse(Command::Inspect, &args(&format!("--path-tiles {size}"))).unwrap();
        let replay = Options::parse(Command::Inspect, &args(&opts.replay())).unwrap();
        assert_eq!(opts.analysis, replay.analysis);
        let v = Inputs::build(&replay).volumes;
        assert!(v.summary.is_none());
        let edges: Vec<_> = v.path_tiles.iter().map(|map| map.edge).collect();
        if size == "all" {
            assert_eq!(edges, [2, 4, 8]);
        } else {
            assert_eq!(edges, [size.parse::<u32>().unwrap()]);
        }
    }
}

#[test]
fn local_modes_cycle_and_replay_independently_of_sun_and_heatmaps() {
    let mut mode = LocalMode::Full;
    for (flag, expected) in [
        ("", LocalMode::Full),
        ("--without local-filter", LocalMode::OpaqueOnly),
        ("--without local-occlusion", LocalMode::Unoccluded),
        ("--without local", LocalMode::Off),
    ] {
        assert_eq!(mode, expected);
        let params = args(&format!("{flag} --without sun-filter"));
        for cmd in [
            Command::Inspect,
            Command::Bench,
            Command::View,
            Command::Capture,
        ] {
            let opts = Options::parse(cmd, &params).unwrap();
            assert_eq!(opts.local, expected);
            assert!(!opts.sun_filter);
            let replay = Options::parse(cmd, &args(&opts.replay())).unwrap();
            assert_eq!(replay.local, expected);
            assert!(!replay.sun_filter);
        }
        mode = mode.next();
    }
    assert_eq!(mode, LocalMode::Full);
    for channel in ["candidates", "dda", "voxel-reads"] {
        for cmd in [Command::View, Command::Capture] {
            let opts = Options::parse(cmd, &args(&format!("--channel {channel}"))).unwrap();
            assert_eq!(CHANNELS[opts.channel], channel);
            assert!(Heatmap::for_channel(channel).is_some());
        }
    }
}

#[test]
fn fixtures_supply_real_lamps_glass_and_non_cube_blockers() {
    let courtyard = Inputs::build(&Options::preset("courtyard"));
    let walls = Inputs::build(&Options::preset("walls"));
    assert_eq!(courtyard.fixture.eye, walls.fixture.eye);
    assert_eq!(courtyard.volumes.lamps, 64);
    assert_eq!(walls.volumes.max_span, 64);
    assert_eq!(walls.volumes.glass, 14);
    let opts = Options::preset("atrium");
    let atrium = Inputs::build(&opts);
    let p = [30, 6, 32];
    assert_eq!(atrium.fixture.blocks[&p], block::STONE_SLAB);
    let data = &atrium.volumes.local;
    let cell = std::array::from_fn(|i| (p[i] - data[i] as i32) as usize);
    let (word, shift) = opts.local_layout.address(cell);
    assert_eq!((data[Field::Local.data_start() + word] >> shift) & 15, 1);
    assert!(atrium.mesh.opaque < atrium.mesh.vertices.len() as u32);
    assert!(atrium.volumes.lamps > 0 && atrium.volumes.glass > 0);
    let cave = Fixture::new("cave");
    assert!(
        !cave
            .blocks
            .contains_key(&cave.eye.floor().as_ivec3().to_array())
    );
    assert!(cave.blocks.keys().any(|p| p[2] < 0));
}

#[test]
fn only_diagnostics_export_counters() {
    use crate::shader::{self, Probe};
    for probe in [Probe::None, Probe::Work, Probe::Audit, Probe::Path] {
        let wgsl = shader::common(
            LocalLayout::Column(Layout::Brick),
            Layout::Linear,
            false,
            probe,
            false,
        );
        let count = probe != Probe::None;
        assert_eq!(wgsl.contains("fn fs_work("), count);
        assert_eq!(wgsl.contains("var<private> work:"), count);
        assert_eq!(wgsl.contains("work.word_reads"), count);
        assert_eq!(wgsl.contains("WORD_EXTENT"), count);
        assert_eq!(wgsl.contains("fn predict_local("), probe == Probe::Audit);
        assert_eq!(wgsl.contains("local_occupancy"), probe == Probe::Audit);
        assert_eq!(wgsl.contains("tile_bits"), probe == Probe::Path);
        assert_eq!(wgsl.contains("fn fs_path("), probe == Probe::Path);
        assert!(!wgsl.contains("visits["));
    }
}

#[test]
#[ignore = "requires a headless render adapter"]
fn complex_frames_and_mixed_layouts() {
    check().unwrap();
}

#[test]
#[ignore = "requires a headless render adapter"]
fn reference_inputs_are_static_while_time_and_light_switches_change_shading() {
    let gpu = Gpu::new(false).unwrap();
    let render = |flags: &str| {
        let args = args(&format!(
            "--look reference --scene atrium --width 127 --height 72 {flags}"
        ));
        let opts = Options::parse(Command::Capture, &args).unwrap();
        picture(&gpu, &opts).unwrap()
    };
    for channel in ["sky-level", "block-level", "ao"] {
        let day = render(&format!("--channel {channel} --time 14400"));
        let night = render(&format!("--channel {channel} --time 64800"));
        assert!(day == night, "{channel}");
        assert!(day.chunks_exact(4).any(|p| p[0] != 0 && p[0] != 255));
    }
    let local = render("--channel local");
    let off = render("--channel local --without local");
    assert!(local != off && off.chunks_exact(4).all(|p| p[..3] == [0; 3]));
    assert!(render("--channel direct") != render("--channel direct --without shadow"));
    assert!(render("--time 14400") != render("--time 64800"));
    assert!(render("--time 0") == render("--time 86400"));
}

#[test]
#[ignore = "requires a headless render adapter"]
fn walls_heatmaps_and_local_color_respond_to_the_same_switches() {
    let gpu = Gpu::new(false).unwrap();
    let image = |channel, mode| {
        let mut opts = Options::preset("walls");
        opts.channel = CHANNELS.iter().position(|&name| name == channel).unwrap();
        opts.size = [127, 72];
        opts.local = mode;
        let rgba = picture(&gpu, &opts).unwrap();
        assert_eq!(rgba.len(), 127 * 72 * 4);
        rgba
    };
    let candidates = image("candidates", LocalMode::Full);
    assert!(candidates == image("candidates", LocalMode::Unoccluded));
    let zero = image("dda", LocalMode::Unoccluded);
    assert!(zero == image("voxel-reads", LocalMode::Unoccluded));
    assert!(zero != image("dda", LocalMode::Full));
    assert!(zero != image("voxel-reads", LocalMode::Full));
    let opaque_only = image("local", LocalMode::OpaqueOnly);
    assert!(opaque_only != image("local", LocalMode::Full));
    assert!(opaque_only != image("local", LocalMode::Unoccluded));
}

#[test]
#[ignore = "requires a headless render adapter"]
fn stage_controls_change_pixels_and_disable_the_corresponding_work() {
    let gpu = Gpu::new(false).unwrap();
    let mut opts = Options::preset("atrium");
    opts.size = [127, 72];
    let original = picture(&gpu, &opts).unwrap();
    assert_eq!(original.len(), 127 * 72 * 4);
    assert!(original.chunks_exact(4).all(|p| p[3] == 255));
    for feature in ["shadow", "sun-filter", "local", "post"] {
        let disabled = Options::parse(
            Command::Capture,
            &args(&format!("{} --without {feature}", opts.replay())),
        )
        .unwrap();
        let pixels = picture(&gpu, &disabled).unwrap();
        assert!(original != pixels, "no change without {feature}");
    }
    opts.local = LocalMode::Off;
    opts.sun_filter = false;
    opts.shadows = false;
    let s = diagnose(&gpu, &Inputs::build(&opts), &opts).unwrap();
    assert_eq!(
        (s.candidates, s.local_reads, s.sun_reads, s.shadowed),
        (0, 0, 0, 0)
    );
    assert!(s.direct_lit > 0);
}
