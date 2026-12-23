use std::sync::atomic::Ordering;

use glam::{Vec3, Vec4};

use super::atlas::{ATLAS_AZIMUTH_VIEWS, ATLAS_SKY_ELEVATION_DEGS, ortho_view_projection};
use super::config::{Layer, ViewMode};
use super::field::{CLOUD_BASE_WORLD_Y, build_distant_cloud_field, project_field_to_band_quads};
use super::mesh::{SPACING, build_near_scene, build_prototype_library};
use super::pipeline::RANDOM_COUNTER;
use super::voxel::{
    ArchetypeChoice, BX, BY, BZ, CloudArchetype, PROTOTYPE_COUNT, generate_cloud,
    generate_cloud_with_archetype,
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
fn plume_worley_ca_archetypes_have_anchored_overhangs_clean_steps_and_seed_diversity() {
    let cumulus = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Cumulus);
    let strato = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Stratocumulus);
    let tower = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Tower);

    for cloud in [&cumulus, &strato, &tower] {
        assert!(cloud.stats.coarse_blocks >= 80, "{:?}", cloud.stats);
        assert!(cloud.stats.merged_boxes >= 6, "{:?}", cloud.stats);
        assert!(cloud.stats.culled_interior_faces > 200, "{:?}", cloud.stats);

        // 1. Every solid block has >= 1 horizontal cardinal neighbor (zero 1-cell isolated vertical needles),
        //    and any overhanging block without a block directly below has >= 2 horizontal neighbors.
        for iy in 0..BY as isize {
            for iz in 0..BZ as isize {
                for ix in 0..BX as isize {
                    if !cloud.is_solid(iy, ix, iz) {
                        continue;
                    }
                    let horiz_neighbors = usize::from(cloud.is_solid(iy, ix - 1, iz))
                        + usize::from(cloud.is_solid(iy, ix + 1, iz))
                        + usize::from(cloud.is_solid(iy, ix, iz - 1))
                        + usize::from(cloud.is_solid(iy, ix, iz + 1));
                    assert!(
                        horiz_neighbors >= 1,
                        "1-cell vertical spike in {:?} at ({ix},{iy},{iz})",
                        cloud.archetype
                    );
                    if iy >= 1 && !cloud.is_solid(iy - 1, ix, iz) {
                        assert!(
                            horiz_neighbors >= 2,
                            "thin 1-cell overhanging bristle in {:?} at ({ix},{iy},{iz})",
                            cloud.archetype
                        );
                    }
                }
            }
        }
    }

    assert!(tower.stats.active_layers >= 8, "{:?}", tower.stats);
    assert!(strato.stats.active_layers <= 4, "{:?}", strato.stats);
    assert!(tower.stats.top_height > strato.stats.top_height + 12.0);

    // 2. Across 6 seeds, Tower & Cumulus morphologies vary substantially (no fixed centered pyramid stamp):
    let towers: Vec<_> = (0..6)
        .map(|s| generate_cloud_with_archetype(7 + s * 37, 0.35, CloudArchetype::Tower))
        .collect();
    let mut min_jaccard = 1.0f32;
    for i in 0..towers.len() {
        for j in (i + 1)..towers.len() {
            let a = towers[i].occupied();
            let b = towers[j].occupied();
            let inter = a.iter().zip(b).filter(|&(&u, &v)| u && v).count();
            let union = a.iter().zip(b).filter(|&(&u, &v)| u || v).count().max(1);
            min_jaccard = min_jaccard.min(inter as f32 / union as f32);
        }
    }
    assert!(
        min_jaccard < 0.55,
        "Tower clouds across seeds are too repetitive (min Jaccard = {min_jaccard:.3})"
    );
}

#[test]
fn distant_xz_field_spans_long_depth_sorted_back_to_front() {
    let field = build_distant_cloud_field(7);
    assert!(
        field.len() > 800,
        "expected rich multi-cluster cloudscape, got {}",
        field.len()
    );
    for pair in field.windows(2) {
        assert!(
            pair[0].distance_m >= pair[1].distance_m,
            "Painter's back-to-front order violated: {} < {}",
            pair[0].distance_m,
            pair[1].distance_m
        );
    }
    let mut yaw_counts = [0usize; 4];
    for inst in &field {
        let deg = inst.cardinal_yaw.degrees();
        assert!(
            matches!(deg, 0.0 | 90.0 | 180.0 | 270.0),
            "non-orthogonal cloud world rotation: {deg}"
        );
        yaw_counts[inst.cardinal_yaw.quarter_turns() as usize] += 1;
    }
    assert!(
        yaw_counts.into_iter().all(|c| c > 100),
        "all 4 cardinal orientations should be represented: {yaw_counts:?}"
    );
    assert!(field.first().unwrap().distance_m > 70_000.0);
    assert!(field.last().unwrap().distance_m < 10_000.0);

    let (ground_win, ground_quads) = project_field_to_band_quads(
        &field,
        120.0,
        0.0,
        [true, true, true],
        &ATLAS_SKY_ELEVATION_DEGS,
        ATLAS_AZIMUTH_VIEWS,
    );
    let (eye_win, _) = project_field_to_band_quads(
        &field,
        CLOUD_BASE_WORLD_Y + 180.0,
        0.0,
        [true, true, true],
        &ATLAS_SKY_ELEVATION_DEGS,
        ATLAS_AZIMUTH_VIEWS,
    );
    let (high_win, _) = project_field_to_band_quads(
        &field,
        2400.0,
        0.0,
        [true, true, true],
        &ATLAS_SKY_ELEVATION_DEGS,
        ATLAS_AZIMUTH_VIEWS,
    );
    assert!(ground_quads.len() >= field.len());
    assert!(
        ground_win[0] > -0.5 && ground_win[0] < 1.5 && ground_win[1] > 8.0,
        "unexpected ground elevation window: {ground_win:?}"
    );
    assert!(eye_win[0] < 0.0 && eye_win[1] > 0.0);
    assert!(high_win[1] < 0.5 && high_win[0] < -8.0);

    let (_, drifted_quads) = project_field_to_band_quads(
        &field,
        120.0,
        4_500.0,
        [true, true, true],
        &ATLAS_SKY_ELEVATION_DEGS,
        ATLAS_AZIMUTH_VIEWS,
    );
    for pair in drifted_quads.windows(2) {
        assert!(
            pair[0].atlas_and_dist[3] >= pair[1].atlas_and_dist[3],
            "wind-drifted quads violated Painter's back-to-front order: {} < {}",
            pair[0].atlas_and_dist[3],
            pair[1].atlas_and_dist[3]
        );
    }
}

#[test]
fn erosion_and_optical_attributes_populate_prototype_library() {
    let smooth = generate_cloud_with_archetype(7, 0.0, CloudArchetype::Cumulus);
    let rough = generate_cloud_with_archetype(7, 0.95, CloudArchetype::Cumulus);
    assert_ne!(smooth.occupied(), rough.occupied());

    let library = build_prototype_library(7, 0.35, ArchetypeChoice::Auto);
    assert_eq!(library.len(), PROTOTYPE_COUNT);
    for proto in &library {
        assert!(!proto.vertices.is_empty());
        assert_eq!(proto.indices.len() % 3, 0);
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
}

#[test]
fn ortho_projection_maps_bounds_into_wgpu_clip_cube() {
    let center = Vec3::new(0.0, 14.0, 0.0);
    let forward = Vec3::new(0.0, 0.0, -1.0);
    let right = Vec3::new(1.0, 0.0, 0.0);
    let up = Vec3::new(0.0, 1.0, 0.0);
    let vp = ortho_view_projection(center, right, up, forward, 56.0, 28.0, 68.0);

    let c = vp * Vec4::new(0.0, 14.0, 0.0, 1.0);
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
        "2400",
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
fn opposite_sun_relights_painter_splats_only_inside_band() {
    let field = build_distant_cloud_field(7);
    let (window, _) = project_field_to_band_quads(
        &field,
        120.0,
        0.0,
        [true, true, true],
        &ATLAS_SKY_ELEVATION_DEGS,
        ATLAS_AZIMUTH_VIEWS,
    );
    let left = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "120",
        "--pitch",
        "-5",
        "--fov",
        "26",
        "--sun-azimuth",
        "-125",
    ]);
    let right = capture_rgb(&[
        "--mode",
        "sky",
        "--player-y",
        "120",
        "--pitch",
        "-5",
        "--fov",
        "26",
        "--sun-azimuth",
        "125",
    ]);

    let mut brighter = 0usize;
    let mut darker = 0usize;
    let (sin_pitch, cos_pitch) = 5.0_f32.to_radians().sin_cos();
    let scale = 13.0_f32.to_radians().tan() / 90.0;
    for (x, y, pixel) in left.enumerate_pixels() {
        let other = right.get_pixel(x, y);
        let u = (x as f32 - 159.5) * scale;
        let v = (89.5 - y as f32) * scale;
        let ray_y = (sin_pitch + v * cos_pitch) / (1.0 + u * u + v * v).sqrt();
        let elevation = ray_y.asin().to_degrees();
        if elevation < window[0] - 0.12 || elevation > window[1] + 0.12 {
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
        "expected bidirectional relighting on XZ-rotated splats, got brighter={brighter}, darker={darker}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn continuous_depth_bands_overlap_and_preserve_clear_corridors() {
    let mut total_cloud_cols = 0usize;
    let mut any_open_corridor = false;
    for yaw in ["0", "90", "180", "270"] {
        let wide = capture_rgb(&[
            "--mode",
            "sky",
            "--player-y",
            "120",
            "--pitch",
            "-5",
            "--fov",
            "60",
            "--yaw",
            yaw,
        ]);
        let cloud_cols = (0..wide.width())
            .filter(|&x| (0..wide.height()).any(|y| wide.get_pixel(x, y)[0] > 92))
            .count();
        total_cloud_cols += cloud_cols;
        if cloud_cols < 290 {
            any_open_corridor = true;
        }
    }
    assert!(total_cloud_cols > 450, "too few clouds: {total_cloud_cols}");
    assert!(
        any_open_corridor,
        "no open clear-sky horizon corridor found"
    );

    let render_layer = |layer| {
        capture_rgb(&[
            "--mode",
            "sky",
            "--player-y",
            "120",
            "--pitch",
            "-4.5",
            "--fov",
            "24",
            "--yaw",
            "0",
            "--layer",
            layer,
        ])
    };
    let l13 = render_layer("1+3");
    let all = render_layer("all");
    let diff_mid = all
        .pixels()
        .zip(l13.pixels())
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 6 || a[1].abs_diff(b[1]) > 6)
        .count();
    assert!(
        diff_mid > 100,
        "14..34km mid-depth band did not contribute visible overlap: {diff_mid}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn time_sliced_64_sector_splat_matches_single_pass_with_zero_crossfade() {
    let single = capture_rgb(&[
        "--mode", "sky", "--pitch", "-5", "--fov", "45", "--slices", "1",
    ]);
    let sliced = capture_rgb(&[
        "--mode", "sky", "--pitch", "-5", "--fov", "45", "--slices", "64",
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
fn near_and_atlas_modes_render_relit_coarse_boxes() {
    let near = capture_rgb(&["--mode", "near", "--count", "3"]);
    let atlas_left = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "-110"]);
    let atlas_right = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "110"]);

    let near_bright = near.pixels().filter(|p| p[2] > 190).count();
    assert!(
        near_bright > 500,
        "near mode missing lit faces: {near_bright}"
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
