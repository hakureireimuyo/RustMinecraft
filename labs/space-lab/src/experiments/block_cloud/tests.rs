use super::*;
use model::{
    ArchetypeChoice, CloudArchetype, NX, NZ, SPACING, TIERS, build_near_scene,
    build_prototype_library, generate_cloud, generate_cloud_with_archetype,
};

#[test]
fn generation_is_reproducible_and_seed_sensitive() {
    let first = generate_cloud(7, 0.35);
    let again = generate_cloud(7, 0.35);
    let other = generate_cloud(8, 0.35);
    assert_eq!(first, again);
    assert_ne!(first.occupied(), other.occupied());
}

#[test]
fn anisotropic_slab_archetypes_have_wide_decks_and_supported_cantilevers() {
    let cumulus = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Cumulus);
    let strato = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Stratocumulus);
    let tower = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Tower);

    for cloud in [&cumulus, &strato, &tower] {
        assert!(cloud.stats.slab_cells > 180, "{:?}", cloud.stats);
        assert!(cloud.stats.merged_boxes >= 4, "{:?}", cloud.stats);
        assert!(
            cloud.stats.merged_boxes < cloud.stats.slab_cells / 4,
            "slabs did not coalesce into broad rectangular terraces: {:?}",
            cloud.stats
        );
        assert!(cloud.stats.culled_interior_faces > 200, "{:?}", cloud.stats);
    }

    assert!(tower.stats.active_tiers >= 7, "{:?}", tower.stats);
    assert!(strato.stats.active_tiers <= 4, "{:?}", strato.stats);
    assert!(
        tower.stats.top_height > strato.stats.top_height + 14.0,
        "tower={:?} strato={:?}",
        tower.stats,
        strato.stats
    );

    // Tower has a broad muscular Tier-1 base AND downwind cantilevered Tier-7 anvil cells.
    let base_cells = (0..NZ as isize)
        .flat_map(|iz| (0..NX as isize).map(move |ix| (ix, iz)))
        .filter(|&(ix, iz)| tower.is_solid(1, ix, iz))
        .count();
    let cantilever_cols = (0..NZ as isize)
        .flat_map(|iz| (0..NX as isize).map(move |ix| (ix, iz)))
        .filter(|&(ix, iz)| tower.is_solid(7, ix, iz) && !tower.is_solid(4, ix, iz))
        .count();
    assert!(base_cells > 120, "tower base too narrow: {base_cells}");
    assert!(
        cantilever_cols > 12,
        "expected downwind anvil cantilever over mid-waist, got {cantilever_cols}"
    );
}

#[test]
fn erosion_and_optical_attributes_populate_prototype_library() {
    let smooth = generate_cloud_with_archetype(7, 0.0, CloudArchetype::Cumulus);
    let rough = generate_cloud_with_archetype(7, 0.9, CloudArchetype::Cumulus);
    assert_ne!(smooth.occupied(), rough.occupied());

    let library = build_prototype_library(7, 0.35, ArchetypeChoice::Auto);
    assert_eq!(library.len(), PROTOTYPE_COUNT);
    for proto in &library {
        assert!(!proto.vertices.is_empty());
        assert_eq!(proto.indices.len() % 3, 0);
        let has_thin_rim = proto.vertices.iter().any(|v| v.intrinsic[0] < 0.55);
        let has_thick_core = proto.vertices.iter().any(|v| v.intrinsic[0] > 0.85);
        let has_macro_occ = proto
            .vertices
            .iter()
            .any(|v| v.occ_cardinal.iter().any(|&o| o > 0.20));
        assert!(
            has_thin_rim && has_thick_core,
            "missing slab thickness gradient"
        );
        assert!(has_macro_occ, "missing 4-cardinal macro optical occlusion");
    }

    let three = build_near_scene(7, 3, 0.35, ArchetypeChoice::Auto);
    assert_eq!(three.clouds.len(), 3);
    let xs: Vec<f32> = three
        .vertices
        .iter()
        .filter(|v| v.intrinsic[3] > 0.5)
        .map(|v| v.position[0])
        .collect();
    let min = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(max - min > SPACING);
    const { assert!(TIERS == 8) };
}

#[test]
fn band_window_tracks_trigonometric_player_altitude_transform() {
    let ground = compute_band_window_deg(120.0);
    let eye_level = compute_band_window_deg(CLOUD_CENTER_WORLD_Y);
    let above_clouds = compute_band_window_deg(2200.0);

    assert!(
        ground[0] > 0.0 && ground[1] > ground[0],
        "ground={ground:?}"
    );
    assert!(
        eye_level[0] < 0.0 && eye_level[1] > 0.0,
        "eye_level={eye_level:?}"
    );
    assert!(
        above_clouds[1] < 0.0 && above_clouds[0] < above_clouds[1],
        "above={above_clouds:?}"
    );
}

#[test]
fn ortho_projection_maps_bounds_into_wgpu_clip_cube() {
    let center = Vec3::new(0.0, 16.0, 0.0);
    let forward = Vec3::new(0.0, 0.0, -1.0);
    let right = Vec3::new(1.0, 0.0, 0.0);
    let up = Vec3::new(0.0, 1.0, 0.0);
    let vp = ortho_view_projection(center, right, up, forward, 56.0, 28.0, 68.0);

    let c = vp * Vec4::new(0.0, 16.0, 0.0, 1.0);
    assert!((c.x).abs() < 1e-5 && (c.y).abs() < 1e-5 && (c.z - 0.5).abs() < 1e-5);
}

#[test]
fn cli_options() {
    use crate::cli::{Command, parse};
    use crate::experiments::ExperimentConfig;

    let command = parse([
        "capture",
        "block-cloud",
        "--seed",
        "11",
        "--mode",
        "sky",
        "--player-y",
        "1650",
        "--archetype",
        "tower",
        "--layer",
        "1+3",
        "--slices",
        "32",
        "--count",
        "2",
        "--erosion",
        "0.6",
        "--sun-azimuth",
        "40",
        "--sun-elevation",
        "30",
    ])
    .unwrap();
    let Command::Capture(invocation) = command else {
        panic!("expected capture");
    };
    let ExperimentConfig::BlockCloud(config) = invocation.experiment else {
        panic!("expected block-cloud config");
    };
    assert_eq!(config.seed, 11);
    assert_eq!(config.mode, ViewMode::Sky);
    assert_eq!(config.player_y, 1650.0);
    assert_eq!(
        config.archetype,
        ArchetypeChoice::Fixed(CloudArchetype::Tower)
    );
    assert_eq!(config.layer, Layer::WithoutMiddle);
    assert_eq!(config.slices, 32);

    assert!(parse(["capture", "block-cloud", "--player-y", "-600"]).is_err());
    assert!(parse(["capture", "block-cloud", "--player-y", "5000"]).is_err());
    assert!(parse(["capture", "block-cloud", "--mode", "cube"]).is_err());
}

fn capture_rgb(extra_args: &[&str]) -> image::RgbImage {
    use crate::cli::{Command, parse};

    let tag = RANDOM_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("block-cloud-test-{}-{tag}.png", std::process::id()));
    let mut args = vec![
        "capture",
        "block-cloud",
        "--seed",
        "7",
        "--width",
        "320",
        "--height",
        "180",
        "--output",
        path.to_str().unwrap(),
    ];
    args.extend_from_slice(extra_args);
    let Command::Capture(invocation) = parse(args).unwrap() else {
        panic!("expected capture");
    };
    crate::capture::capture(&invocation).unwrap();
    let frame = image::open(&path).unwrap().into_rgb8();
    let _ = std::fs::remove_file(path);
    frame
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn player_world_height_shifts_clouds_from_above_horizon_to_below_horizon_overlook() {
    // Level horizon camera (`pitch = 0`, `fov = 34`): top half is sky (> 0 deg), bottom half is sea (< 0 deg).
    let low_player = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "120",
        "--pitch",
        "0",
        "--fov",
        "34",
    ]);
    let high_player = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "2200",
        "--pitch",
        "0",
        "--fov",
        "34",
    ]);

    let mut changed_upper_sky = 0usize;
    let mut changed_lower_sea = 0usize;
    for (x, y, a) in low_player.enumerate_pixels() {
        let b = high_player.get_pixel(x, y);
        let differs = a[0].abs_diff(b[0]) > 10 || a[1].abs_diff(b[1]) > 10;
        if y < 84 {
            changed_upper_sky += usize::from(differs);
        } else if y > 96 {
            changed_lower_sea += usize::from(differs);
        }
    }
    assert!(
        changed_upper_sky > 400 && changed_lower_sea > 400,
        "expected clouds to move from upper sky to lower cloud-sea overlook: upper={changed_upper_sky}, lower={changed_lower_sea}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn opposite_sun_relights_xz_turntable_impostors_only_inside_band() {
    let window = compute_band_window_deg(120.0);
    let left = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "120",
        "--pitch",
        "-6",
        "--fov",
        "24",
        "--sun-azimuth",
        "-125",
    ]);
    let right = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "120",
        "--pitch",
        "-6",
        "--fov",
        "24",
        "--sun-azimuth",
        "125",
    ]);

    let mut brighter = 0usize;
    let mut darker = 0usize;
    let (sin_pitch, cos_pitch) = 6.0_f32.to_radians().sin_cos();
    let scale = 12.0_f32.to_radians().tan() / 90.0;
    for (x, y, pixel) in left.enumerate_pixels() {
        let other = right.get_pixel(x, y);
        let u = (x as f32 - 159.5) * scale;
        let v = (89.5 - y as f32) * scale;
        let ray_y = (sin_pitch + v * cos_pitch) / (1.0 + u * u + v * v).sqrt();
        let elevation = ray_y.asin().to_degrees();
        if elevation < window[0] - 0.1 || elevation > window[1] + 0.1 {
            assert_eq!(
                pixel, other,
                "pixel outside band changed at ({x}, {y}) el={elevation:.2}"
            );
        } else {
            let delta = i16::from(pixel[0]) - i16::from(other[0]);
            brighter += usize::from(delta > 10);
            darker += usize::from(delta < -10);
        }
    }
    assert!(
        brighter > 80 && darker > 80,
        "expected bidirectional relighting on XZ-rotated views, got brighter={brighter}, darker={darker}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn three_distance_rings_leave_sky_gaps_and_occlude_front_to_back() {
    for yaw in ["0", "90", "180", "270"] {
        let wide = capture_rgb(&[
            "--mode",
            "sky",
            "--player-y",
            "120",
            "--pitch",
            "-6",
            "--fov",
            "60",
            "--yaw",
            yaw,
        ]);
        let cloud_cols = (0..wide.width())
            .filter(|&x| (0..wide.height()).any(|y| wide.get_pixel(x, y)[0] > 92))
            .count();
        assert!(
            cloud_cols > 45 && cloud_cols < 312,
            "yaw={yaw}: expected both cloud banks and clear sky gaps, got {cloud_cols}/320 columns"
        );
    }

    let render_layer = |layer| {
        capture_rgb(&[
            "--mode",
            "sky",
            "--player-y",
            "120",
            "--pitch",
            "-5.5",
            "--fov",
            "20",
            "--yaw",
            "0",
            "--layer",
            layer,
        ])
    };
    let l1 = render_layer("1");
    let l2 = render_layer("2");
    let l3 = render_layer("3");
    let l13 = render_layer("1+3");
    let all = render_layer("all");

    let diff_without_mid = all
        .pixels()
        .zip(l13.pixels())
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 8 || a[1].abs_diff(b[1]) > 8)
        .count();
    let diff_without_front = all
        .pixels()
        .zip(l2.pixels())
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 8 || a[1].abs_diff(b[1]) > 8)
        .count();
    let l1_visible = l1.pixels().filter(|p| p[0] > 95).count();
    let l3_visible = l3.pixels().filter(|p| p[0] > 105).count();

    assert!(l1_visible > 120, "farthest 25km ring empty: {l1_visible}");
    assert!(l3_visible > 200, "nearest 7.2km ring empty: {l3_visible}");
    assert!(
        diff_without_mid > 120,
        "middle 13.5km ring contributed too few pixels: {diff_without_mid}"
    );
    assert!(
        diff_without_front > 250,
        "front/rear rings did not alter middle ring: {diff_without_front}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn time_sliced_64_sector_bake_matches_single_pass_with_zero_crossfade() {
    let single = capture_rgb(&[
        "--mode", "sky", "--pitch", "-6", "--fov", "45", "--slices", "1",
    ]);
    let sliced = capture_rgb(&[
        "--mode", "sky", "--pitch", "-6", "--fov", "45", "--slices", "64",
    ]);
    for (x, y, a) in single.enumerate_pixels() {
        let b = sliced.get_pixel(x, y);
        for ch in 0..3 {
            assert!(
                a[ch].abs_diff(b[ch]) <= 1,
                "slice seam mismatch at ({x}, {y}) ch={ch}: {:?} vs {:?}",
                a,
                b
            );
        }
    }
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn near_and_atlas_modes_render_relit_anisotropic_slabs() {
    let near = capture_rgb(&["--mode", "near", "--count", "3"]);
    let atlas_left = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "-110"]);
    let atlas_right = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "110"]);

    let near_bright = near.pixels().filter(|p| p[2] > 190).count();
    assert!(
        near_bright > 500,
        "near mode missing lit slab faces: {near_bright}"
    );

    let atlas_changed = atlas_left
        .pixels()
        .zip(atlas_right.pixels())
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 10)
        .count();
    assert!(
        atlas_changed > 800,
        "atlas diagnostic mode did not respond to sun relighting: {atlas_changed}"
    );
}
