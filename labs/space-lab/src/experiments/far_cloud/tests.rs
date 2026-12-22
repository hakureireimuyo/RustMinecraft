use super::*;

#[test]
fn seed_maps_to_reproducible_random_controls_and_new_seeds_differ() {
    let fixed = seed_uniforms(7);
    assert_eq!(fixed, seed_uniforms(7));
    assert_ne!(fixed, seed_uniforms(8));
    assert!(fixed.iter().all(|value| (0.0..1.0).contains(value)));
    let first = random_seed();
    let second = random_seed();
    assert_ne!(first, second);
}

fn render_frame(yaw: &str, fov: &str, azimuth: &str, layer: &str, bump: &str) -> image::RgbImage {
    use crate::cli::{Command, parse};

    let path = std::env::temp_dir().join(format!(
        "far-cloud-{}-{yaw}-{fov}-{azimuth}-{layer}-{bump}.png",
        std::process::id()
    ));
    let Command::Capture(invocation) = parse([
        "capture",
        "far-cloud",
        "--seed",
        "7",
        "--layer",
        layer,
        "--yaw",
        yaw,
        "--width",
        "320",
        "--height",
        "180",
        "--pitch",
        "-3",
        "--fov",
        fov,
        "--sun-azimuth",
        azimuth,
        "--bump",
        bump,
        "--output",
        path.to_str().unwrap(),
    ])
    .unwrap() else {
        panic!("expected capture");
    };
    crate::capture::capture(&invocation).unwrap();
    let frame = image::open(&path).unwrap().into_rgb8();
    std::fs::remove_file(path).unwrap();
    frame
}

fn render_model_frame(model: &str) -> image::RgbImage {
    use crate::cli::{Command, parse};

    let path = std::env::temp_dir().join(format!(
        "far-cloud-model-{}-{model}.png",
        std::process::id()
    ));
    let Command::Capture(invocation) = parse([
        "capture",
        "far-cloud",
        "--seed",
        "7",
        "--model",
        model,
        "--width",
        "320",
        "--height",
        "180",
        "--pitch",
        "-3",
        "--fov",
        "18",
        "--output",
        path.to_str().unwrap(),
    ])
    .unwrap() else {
        panic!("expected capture");
    };
    crate::capture::capture(&invocation).unwrap();
    let frame = image::open(&path).unwrap().into_rgb8();
    std::fs::remove_file(path).unwrap();
    frame
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn cloud_shells_leave_open_sky_around_the_horizon() {
    // Each frame covers slightly more than 90 degrees horizontally.
    for yaw in ["0", "90", "180", "270"] {
        let frame = render_frame(yaw, "60", "-146", "all", "1");
        let visible = (0..frame.width())
            .filter(|&x| (0..frame.height()).any(|y| frame.get_pixel(x, y)[0] > 110))
            .count();
        assert!(visible < 310, "yaw={yaw}: {visible} bright columns");
    }
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn middle_slice_fills_the_bank_while_both_faces_remain_visible() {
    let render = |layer| render_frame("0", "18", "-146", layer, "1");
    let first = render("1");
    let second = render("2");
    let third = render("3");
    let faces = render("1+3");
    let all = render("all");
    let mut rear_visible = 0;
    let mut middle_over_rear = 0;
    let mut front_over_middle = 0;
    for (x, y, pixel) in all.enumerate_pixels() {
        let rear = first.get_pixel(x, y);
        let middle = second.get_pixel(x, y);
        let front = third.get_pixel(x, y);
        let without_middle = faces.get_pixel(x, y);
        // Red above 110 excludes the diagnostic background in this view.
        if rear[0] > 110 {
            rear_visible += usize::from(pixel == rear && pixel == without_middle);
            if middle[0] > 110 && pixel[0].abs_diff(without_middle[0]) > 10 {
                middle_over_rear += 1;
            }
        }
        if front[0] > 110 && middle[0] > 110 && front[0].abs_diff(middle[0]) > 10 {
            front_over_middle += usize::from(pixel == front && pixel == without_middle);
        }
    }
    assert!(rear_visible > 20, "rear visible: {rear_visible}");
    assert!(
        middle_over_rear > 20,
        "middle over rear: {middle_over_rear}"
    );
    assert!(
        front_over_middle > 20,
        "front over middle: {front_over_middle}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn opposite_sun_azimuths_relight_both_sides_only_inside_the_band() {
    let left = render_frame("0", "18", "-146", "all", "1");
    let right = render_frame("0", "18", "146", "all", "1");
    let mut brighter = 0;
    let mut darker = 0;
    let (sin_pitch, cos_pitch) = 3.0_f32.to_radians().sin_cos();
    let scale = 9.0_f32.to_radians().tan() / 90.0;
    for (x, y, pixel) in left.enumerate_pixels() {
        let other = right.get_pixel(x, y);
        let u = (x as f32 - 159.5) * scale;
        let v = (89.5 - y as f32) * scale;
        let ray_y = (sin_pitch + v * cos_pitch) / (1.0 + u * u + v * v).sqrt();
        if !(0.25..=7.5).contains(&ray_y.asin().to_degrees()) {
            assert_eq!(pixel, other, "background changed at ({x}, {y})");
        }
        let delta = i16::from(pixel[1]) - i16::from(other[1]);
        brighter += usize::from(delta > 15);
        darker += usize::from(delta < -15);
    }
    assert!(
        brighter > 100 && darker > 100,
        "{brighter} brighter, {darker} darker"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn bumps_affect_highlights_and_midtones_but_fade_at_coarse_resolution() {
    let render = |fov, bump| render_frame("0", fov, "-146", "all", bump);
    let base = render("18", "0");
    let detailed = render("18", "1");
    let mut highlights = 0;
    let mut midtones = 0;
    for (a, b) in base.pixels().zip(detailed.pixels()) {
        if a[0].abs_diff(b[0]) > 8 {
            highlights += usize::from(a[0] >= 165);
            midtones += usize::from((115..165).contains(&a[0]));
        }
    }
    assert!(
        highlights > 20 && midtones > 20,
        "{highlights} highlights, {midtones} midtones"
    );

    // At the center of this wide view both scales fall below the cutoff.
    let wide = render("110", "0");
    let filtered = render("110", "1");
    for (x, y, pixel) in wide.enumerate_pixels() {
        if (120..200).contains(&x) {
            assert_eq!(pixel, filtered.get_pixel(x, y));
        }
    }
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn dynamic_clouds_change_only_the_horizon_band() {
    let domes = render_model_frame("domes");
    let dynamic = render_model_frame("dynclouds");
    let mut changed_inside = 0usize;
    let (sin_pitch, cos_pitch) = 3.0_f32.to_radians().sin_cos();
    let scale = 9.0_f32.to_radians().tan() / 90.0;
    for (x, y, pixel) in domes.enumerate_pixels() {
        let other = dynamic.get_pixel(x, y);
        let u = (x as f32 - 159.5) * scale;
        let v = (89.5 - y as f32) * scale;
        let ray_y = (sin_pitch + v * cos_pitch) / (1.0 + u * u + v * v).sqrt();
        let elevation = ray_y.asin().to_degrees();
        if (0.25..=7.5).contains(&elevation) {
            changed_inside +=
                usize::from(pixel[0].abs_diff(other[0]) > 8 || pixel[1].abs_diff(other[1]) > 8);
        } else {
            assert_eq!(pixel, other, "background changed at ({x}, {y})");
        }
    }
    assert!(
        changed_inside > 200,
        "only {changed_inside} pixels differ inside the band"
    );
}

#[test]
fn cli_options() {
    use crate::cli::{Command, parse};
    use crate::experiments::ExperimentConfig;
    let Command::Capture(invocation) = parse([
        "capture",
        "far-cloud",
        "--seed",
        "91",
        "--sun-azimuth",
        "35",
        "--sun-elevation",
        "28",
    ])
    .unwrap() else {
        panic!("expected capture");
    };
    let ExperimentConfig::FarCloud(config) = invocation.experiment else {
        panic!("expected far-cloud");
    };
    assert_eq!(config.seed, 91);
    assert_eq!(config.bump, 1.0);
    assert_eq!(config.model, Model::Domes);
    for value in ["domes", "dynclouds"] {
        assert!(parse(["capture", "far-cloud", "--model", value]).is_ok());
    }
    assert!(parse(["capture", "far-cloud", "--model", "horizon"]).is_err());
    let Command::Capture(invocation) =
        parse(["capture", "far-cloud", "--model", "dynclouds"]).unwrap()
    else {
        panic!("expected capture");
    };
    let ExperimentConfig::FarCloud(dynamic) = invocation.experiment else {
        panic!("expected far-cloud");
    };
    assert_eq!(dynamic.model, Model::DynamicClouds);
    for value in ["0", "2"] {
        assert!(parse(["capture", "far-cloud", "--bump", value]).is_ok());
    }
    for value in ["-0.1", "2.1"] {
        assert!(parse(["capture", "far-cloud", "--bump", value]).is_err());
    }
    assert_eq!(config.layer, Layer::All);
    assert_eq!(
        FarCloudConfig::parse(&["--layer".into(), "1+3".into()])
            .unwrap()
            .layer,
        Layer::WithoutMiddle
    );
    assert!(parse(["capture", "far-cloud", "--layer", "low"]).is_err());
    assert!(parse(["capture", "far-cloud", "--layer", "bad"]).is_err());
    assert_eq!(config.sun_azimuth, 35.0);
    assert_eq!(config.sun_elevation, 28.0);
    assert_eq!(config.haze, FarCloudConfig::default().haze);
    assert!(parse(["capture", "far-cloud", "--sun-azimuth", "181"]).is_err());
    assert!(parse(["capture", "far-cloud", "--sun-elevation", "3"]).is_ok());
    assert!(parse(["capture", "far-cloud", "--sun-elevation", "2.9"]).is_err());
    assert!(parse(["capture", "far-cloud", "--time", "12"]).is_err());
}
