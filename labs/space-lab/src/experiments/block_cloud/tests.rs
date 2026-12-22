use std::collections::VecDeque;

use super::*;
use model::{
    ArchetypeChoice, CloudArchetype, GRID_X, GRID_Y, GRID_Z, SPACING, build_near_scene,
    build_prototype_library, generate_cloud, generate_cloud_with_archetype,
};

#[test]
fn generation_is_reproducible_and_seed_sensitive() {
    let first = generate_cloud(7, 0.35);
    let again = generate_cloud(7, 0.35);
    let other = generate_cloud(8, 0.35);
    assert_eq!(first, again);
    assert_ne!(first.cells(), other.cells());
}

#[test]
fn all_three_archetypes_produce_distinct_multi_scale_profiles_and_overhangs() {
    let cumulus = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Cumulus);
    let strato = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Stratocumulus);
    let tower = generate_cloud_with_archetype(11, 0.35, CloudArchetype::Tower);

    for cloud in [&cumulus, &strato, &tower] {
        assert!(cloud.stats.coarse_blocks > 25, "{:?}", cloud.stats);
        assert!(cloud.stats.medium_blocks > 60, "{:?}", cloud.stats);
        assert!(cloud.stats.fine_blocks > 80, "{:?}", cloud.stats);
        assert!(cloud.stats.faces > 800, "{:?}", cloud.stats);
        assert!(
            cloud.stats.culled_interior_faces > 100,
            "cross-scale interior culling did not fire: {:?}",
            cloud.stats
        );
    }
    assert!(
        tower.stats.top_height > strato.stats.top_height + 8.0,
        "tower={:?} strato={:?}",
        tower.stats,
        strato.stats
    );

    // Verify the Tower archetype genuinely creates overhanging anvil voxels above empty air.
    let mut overhang_columns = 0usize;
    for iz in 0..GRID_Z as isize {
        for ix in 0..GRID_X as isize {
            let low_empty = (0..10).all(|iy| !tower.is_solid(ix, iy, iz));
            let high_solid = (16..GRID_Y as isize).any(|iy| tower.is_solid(ix, iy, iz));
            if low_empty && high_solid {
                overhang_columns += 1;
            }
        }
    }
    assert!(
        overhang_columns > 30,
        "expected overhanging anvil columns in Tower archetype, got {overhang_columns}"
    );
}

#[test]
fn cloud_body_is_a_single_connected_component() {
    for seed in [3, 7, 19] {
        for kind in [
            CloudArchetype::Cumulus,
            CloudArchetype::Stratocumulus,
            CloudArchetype::Tower,
        ] {
            let cloud = generate_cloud_with_archetype(seed, 0.65, kind);
            let mut start = None;
            let mut total_solid = 0usize;
            for iy in 0..GRID_Y as isize {
                for iz in 0..GRID_Z as isize {
                    for ix in 0..GRID_X as isize {
                        if cloud.is_solid(ix, iy, iz) {
                            total_solid += 1;
                            if start.is_none() {
                                start = Some((ix, iy, iz));
                            }
                        }
                    }
                }
            }
            let start = start.expect("cloud must not be empty");
            let mut visited = vec![false; GRID_X * GRID_Y * GRID_Z];
            let idx_of = |x: isize, y: isize, z: isize| {
                ((y as usize) * GRID_Z + (z as usize)) * GRID_X + x as usize
            };
            let mut queue = VecDeque::from([start]);
            visited[idx_of(start.0, start.1, start.2)] = true;
            let mut reached = 0usize;
            while let Some((x, y, z)) = queue.pop_front() {
                reached += 1;
                for [dx, dy, dz] in [
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ] {
                    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                    if cloud.is_solid(nx, ny, nz) && !visited[idx_of(nx, ny, nz)] {
                        visited[idx_of(nx, ny, nz)] = true;
                        queue.push_back((nx, ny, nz));
                    }
                }
            }
            assert_eq!(
                reached, total_solid,
                "disconnected voxel debris in {kind:?} seed {seed}"
            );
        }
    }
}

#[test]
fn erosion_and_intrinsic_ao_and_occlusion_populate_prototype_meshes() {
    let smooth = generate_cloud_with_archetype(7, 0.0, CloudArchetype::Cumulus);
    let rough = generate_cloud_with_archetype(7, 0.9, CloudArchetype::Cumulus);
    assert_ne!(smooth.cells(), rough.cells());

    let library = build_prototype_library(7, 0.35, ArchetypeChoice::Auto);
    assert_eq!(library.len(), PROTOTYPE_COUNT);
    for proto in &library {
        assert!(!proto.vertices.is_empty());
        assert_eq!(proto.indices.len() % 3, 0);
        let has_crevice_ao = proto.vertices.iter().any(|v| v.intrinsic[0] < 0.85);
        let has_open_ao = proto.vertices.iter().any(|v| v.intrinsic[0] > 0.99);
        let has_self_occ = proto
            .vertices
            .iter()
            .any(|v| v.occ_cardinal.iter().any(|&o| o > 0.25));
        assert!(
            has_crevice_ao && has_open_ao,
            "missing MC vertex AO contrast"
        );
        assert!(has_self_occ, "missing 4-cardinal voxel self-occlusion");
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
    let center = Vec3::new(0.0, 17.5, 0.0);
    let forward = Vec3::new(0.0, 0.0, -1.0);
    let right = Vec3::new(1.0, 0.0, 0.0);
    let up = Vec3::new(0.0, 1.0, 0.0);
    let vp = ortho_view_projection(center, right, up, forward, 35.0, 22.0, 48.0);

    let c = vp * Vec4::new(0.0, 17.5, 0.0, 1.0);
    assert!((c.x).abs() < 1e-5 && (c.y).abs() < 1e-5 && (c.z - 0.5).abs() < 1e-5);

    let top_right_near = vp * Vec4::new(17.5, 28.5, 24.0, 1.0);
    let bottom_left_far = vp * Vec4::new(-17.5, 6.5, -24.0, 1.0);
    assert!(top_right_near.x > 0.4 && top_right_near.y > 0.4);
    assert!(bottom_left_far.x < -0.4 && bottom_left_far.y < -0.4);
    assert!(top_right_near.z < bottom_left_far.z);
    assert!((0.0..=1.0).contains(&top_right_near.z));
    assert!((0.0..=1.0).contains(&bottom_left_far.z));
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
        "near",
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
        "--width",
        "640",
        "--height",
        "360",
    ])
    .unwrap();
    let Command::Capture(invocation) = command else {
        panic!("expected capture");
    };
    let ExperimentConfig::BlockCloud(config) = invocation.experiment else {
        panic!("expected block-cloud config");
    };
    assert_eq!(config.seed, 11);
    assert_eq!(config.mode, ViewMode::Near);
    assert_eq!(
        config.archetype,
        ArchetypeChoice::Fixed(CloudArchetype::Tower)
    );
    assert_eq!(config.layer, Layer::WithoutMiddle);
    assert_eq!(config.slices, 32);
    assert_eq!(config.count, 2);
    assert!((config.erosion - 0.6).abs() < f32::EPSILON);
    assert_eq!(config.sun_azimuth, 40.0);
    assert_eq!(config.sun_elevation, 30.0);

    for mode in ["sky", "near", "atlas"] {
        assert!(parse(["capture", "block-cloud", "--mode", mode]).is_ok());
    }
    assert!(parse(["capture", "block-cloud", "--mode", "cube"]).is_err());
    assert!(parse(["capture", "block-cloud", "--archetype", "cirrus"]).is_err());
    assert!(parse(["capture", "block-cloud", "--slices", "0"]).is_err());
    assert!(parse(["capture", "block-cloud", "--slices", "65"]).is_err());
    assert!(parse(["capture", "block-cloud", "--count", "0"]).is_err());
    assert!(parse(["capture", "block-cloud", "--count", "6"]).is_err());
    assert!(parse(["capture", "block-cloud", "--erosion", "-0.1"]).is_err());
    assert!(parse(["capture", "block-cloud", "--erosion", "1.1"]).is_err());
    assert!(parse(["capture", "block-cloud", "--time", "12"]).is_err());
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
fn opposite_sun_relights_distant_impostors_only_inside_the_equirectangular_band() {
    let left = capture_rgb(&[
        "--mode",
        "sky",
        "--pitch",
        "-3",
        "--fov",
        "18",
        "--sun-azimuth",
        "-125",
    ]);
    let right = capture_rgb(&[
        "--mode",
        "sky",
        "--pitch",
        "-3",
        "--fov",
        "18",
        "--sun-azimuth",
        "125",
    ]);

    let mut brighter = 0usize;
    let mut darker = 0usize;
    let (sin_pitch, cos_pitch) = 3.0_f32.to_radians().sin_cos();
    let scale = 9.0_f32.to_radians().tan() / 90.0;
    for (x, y, pixel) in left.enumerate_pixels() {
        let other = right.get_pixel(x, y);
        let u = (x as f32 - 159.5) * scale;
        let v = (89.5 - y as f32) * scale;
        let ray_y = (sin_pitch + v * cos_pitch) / (1.0 + u * u + v * v).sqrt();
        let elevation = ray_y.asin().to_degrees();
        if !(0.20..=9.30).contains(&elevation) {
            assert_eq!(
                pixel, other,
                "pixel outside band changed at ({x}, {y}) el={elevation:.2}"
            );
        } else {
            let delta = i16::from(pixel[0]) - i16::from(other[0]);
            brighter += usize::from(delta > 12);
            darker += usize::from(delta < -12);
        }
    }
    assert!(
        brighter > 80 && darker > 80,
        "expected bidirectional relighting on mirrored/rotated views, got brighter={brighter}, darker={darker}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn three_depth_layers_leave_sky_gaps_and_occlude_front_to_back() {
    // Unobstructed diagnostic sky/sea across all 360 degrees has red <= 84 in sRGB.
    for yaw in ["0", "90", "180", "270"] {
        let wide = capture_rgb(&[
            "--mode", "sky", "--pitch", "-3", "--fov", "60", "--yaw", yaw,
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
            "--mode", "sky", "--pitch", "-3", "--fov", "18", "--yaw", "0", "--layer", layer,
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
    let l1_visible = l1.pixels().filter(|p| p[0] > 105).count();
    let l3_visible = l3.pixels().filter(|p| p[0] > 110).count();

    assert!(l1_visible > 200, "farthest layer empty: {l1_visible}");
    assert!(l3_visible > 200, "nearest layer empty: {l3_visible}");
    assert!(
        diff_without_mid > 150,
        "middle layer contributed too few visible pixels: {diff_without_mid}"
    );
    assert!(
        diff_without_front > 300,
        "front/rear layers did not alter middle layer: {diff_without_front}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn time_sliced_64_sector_equirectangular_bake_matches_single_pass_bake() {
    let single = capture_rgb(&[
        "--mode", "sky", "--pitch", "-3", "--fov", "45", "--slices", "1",
    ]);
    let sliced = capture_rgb(&[
        "--mode", "sky", "--pitch", "-3", "--fov", "45", "--slices", "64",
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
fn near_and_atlas_modes_render_relit_prototypes() {
    let near = capture_rgb(&["--mode", "near", "--count", "3"]);
    let atlas_left = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "-110"]);
    let atlas_right = capture_rgb(&["--mode", "atlas", "--sun-azimuth", "110"]);

    let near_bright = near.pixels().filter(|p| p[2] > 185).count();
    assert!(
        near_bright > 500,
        "near mode missing lit cloud faces: {near_bright}"
    );

    let atlas_changed = atlas_left
        .pixels()
        .zip(atlas_right.pixels())
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 12)
        .count();
    assert!(
        atlas_changed > 800,
        "atlas diagnostic mode did not respond to sun relighting: {atlas_changed}"
    );
}
