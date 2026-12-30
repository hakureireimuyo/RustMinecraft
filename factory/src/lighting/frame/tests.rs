use super::*;
use crate::lighting::layout::{Field, Layout};
use mc_content::block;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn overrides_replay_in_any_order_and_modes_do_not_silently_ignore_flags() {
    let opts = Options::parse(Command::Capture, &args(
        "--time 200 --scene walls --local-layout brick --sun-layout morton --without shadow --without post",
    )).unwrap();
    assert_eq!(opts.time, 200.);
    assert_eq!(opts.local_layout, Layout::Brick);
    assert_eq!(opts.sun_layout, Layout::Morton);
    assert!(!opts.shadows && !opts.post);
    assert_eq!(
        Options::parse(Command::Capture, &args(&opts.replay()))
            .unwrap()
            .replay(),
        opts.replay()
    );
    for (cmd, text) in [
        (Command::Bench, "--channel shadow"),
        (Command::Bench, "--channel dda"),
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
    let (word, shift) = Field::Local.address(opts.local_layout, cell);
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
    for count in [true, false] {
        let wgsl = crate::lighting::shader::common(Layout::Brick, Layout::Linear, count, false);
        assert_eq!(wgsl.contains("fn fs_work("), count);
        assert_eq!(wgsl.contains("var<private> work:"), count);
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
