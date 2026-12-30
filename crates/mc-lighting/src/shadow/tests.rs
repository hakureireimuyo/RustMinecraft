use super::*;

fn projection(sun: Vec3) -> Projection {
    Projection::new(sun, 2048)
}

fn light_matrix(center: Vec3, sun: Vec3, radius: f32) -> Mat4 {
    projection(sun).cascade(center, radius).matrix(Vec3::ZERO)
}

#[test]
fn vertical_sun_has_a_finite_basis_and_matching_depth_scale() {
    let eye = Vec3::new(32., 64., -16.);
    for sun in [
        Vec3::Y,
        -Vec3::Y,
        sun_direction(DAY_CYCLE_SECONDS * 0.25),
        sun_direction(DAY_CYCLE_SECONDS * 0.75),
    ] {
        let projection = projection(sun);
        for (radius, depth) in RADII.into_iter().zip(projection.depth_ranges()) {
            let matrix = projection.cascade(eye, radius).matrix(eye);
            assert!(matrix.is_finite() && matrix.determinant() != 0.);
            let receiver = matrix.project_point3(Vec3::ZERO);
            let caster = matrix.project_point3(sun * 64.);
            assert!((receiver.truncate() - caster.truncate()).length() < 1e-5);
            assert!(((receiver.z - caster.z) * depth - 64.).abs() < 0.001);
        }
    }
}

#[test]
fn host_height_affects_the_projection_and_its_cache_key() {
    let low = Projection::new(Vec3::Y, 512);
    let high = Projection::new(Vec3::Y, 2048);
    assert_eq!(high.depth_ranges()[0] - low.depth_ranges()[0], 1536.);
    assert_ne!(
        low.cascade(Vec3::ZERO, RADII[0]),
        high.cascade(Vec3::ZERO, RADII[0])
    );
}

#[test]
fn anchor_changes_rebase_the_same_world_shadow_and_far_layers_move_less() {
    let sun = sun_direction(7200.);
    let far = projection(sun).cascade(Vec3::ZERO, RADII[3]);
    assert_eq!(far, projection(sun).cascade(Vec3::X * 2., RADII[3]));
    assert_ne!(
        projection(sun).cascade(Vec3::ZERO, RADII[0]),
        projection(sun).cascade(Vec3::X * 2., RADII[0])
    );
    let eye = Vec3::new(1_000_000., 81., -200_000.);
    let c = projection(sun).cascade(eye, RADII[0]);
    let a = c.matrix(eye).project_point3(Vec3::ZERO);
    let b = c.matrix(eye + Vec3::X).project_point3(-Vec3::X);
    assert!(a.distance(b) < 1e-5);
    assert!(world_texels()[0] <= 1. / 64.);
    assert!(SIZE * SIZE * CASCADES as u32 <= 3 * 2048 * 2048);
}

#[test]
fn sun_ray_uses_same_texel_and_caster_is_closer_to_the_light() {
    let receiver = Vec3::new(100.0, 60.0, -180.0);
    let sun = sun_direction(0.0);
    let matrix = light_matrix(receiver, sun, RADII[0]);
    let a = matrix.project_point3(receiver);
    let b = matrix.project_point3(receiver + sun * 150.0);
    assert!(a.truncate().abs().max_element() <= SNAP as f32 / SIZE as f32 + 0.00001);
    assert!((a.truncate() - b.truncate()).length() < 0.00001);
    assert!(0.0 < b.z && b.z < a.z && a.z < 1.0);
}

#[test]
fn low_sun_depth_keeps_distant_mountain_casters_inside_the_map() {
    let sunrise = sun_direction(time_at_elevation(1.0, true));
    let center = Vec3::new(100.0, 40.0, -180.0);
    let matrix = light_matrix(center, sunrise, RADII[0]);
    let projected_center = matrix * glam::Vec4::new(center.x, center.y, center.z, 1.0);
    let center_depth = projected_center.z / projected_center.w;
    // 同一束阳光上的山体与平原共享光空间 XY，只沿深度轴前移。
    for distance in [150.0, 1_000.0, 4_000.0, MAX_CASTER_REACH] {
        let projected = matrix.project_point3(center + sunrise * distance);
        assert!(
            projected.z > 0.0 && projected.z < center_depth,
            "caster at {distance} blocks lost: {projected:?}, receiver {center_depth}"
        );
        assert!(
            projected.x.abs() <= SNAP as f32 / SIZE as f32 + 0.00001
                && projected.y.abs() <= SNAP as f32 / SIZE as f32 + 0.00001,
            "caster at {distance} blocks drifted in light XY: {projected:?}"
        );
    }
    let high_sun = sun_direction(time_at_elevation(60.0, true));
    assert!(projection(sunrise).reach > projection(high_sun).reach);
    assert!(projection(sunrise).depth_ranges()[0] > projection(high_sun).depth_ranges()[0]);
    assert!(
        projection(sunrise).depth_ranges()[..CASCADES]
            .windows(2)
            .all(|pair| pair[1] > pair[0])
    );
}

#[test]
fn cascades_cover_increasing_areas() {
    let sun = sun_direction(0.0);
    let center = Vec3::new(12.0, 80.0, -5.0);
    let rotation = light_rotation(sun);
    let axis_x = rotation.inverse().transform_vector3(Vec3::X);
    let axis_y = rotation.inverse().transform_vector3(Vec3::Y);
    let mut previous_reach = 0.0;
    for (index, radius) in RADII.iter().enumerate() {
        let matrix = light_matrix(center, sun, *radius);
        for axis in [axis_x, axis_y] {
            let inside = matrix.project_point3(center + axis * radius * 0.95);
            let outside = matrix.project_point3(center + axis * radius * 1.05);
            assert!(
                inside.truncate().abs().max_element() <= 1.0,
                "cascade {index}: inside={inside:?}"
            );
            assert!(
                outside.truncate().abs().max_element() > 1.0,
                "cascade {index}: outside={outside:?}"
            );
        }
        assert!(*radius > previous_reach, "cascade radii grow");
        previous_reach = *radius;
    }
}

#[test]
fn time_at_elevation_round_trips_through_the_sun_model() {
    for (elevation, rising) in [
        (90.0, true),
        (6.0, true),
        (0.0, true),
        (0.0, false),
        (-6.0, false),
        (-18.0, false),
        (-90.0, false),
    ] {
        let time = time_at_elevation(elevation, rising);
        let altitude = sun_direction(time).y.asin().to_degrees();
        assert!(
            (altitude - elevation).abs() < 0.01,
            "elevation {elevation} rising {rising} -> {time}s gives {altitude}"
        );
    }
}

#[test]
fn day_cycle_starts_at_sunrise_and_repeats() {
    // 0 秒正好日出（高度角 0°、正在上升），四分之一周期是正午，四分之三是午夜。
    let sunrise = sun_direction(0.0);
    let noon = sun_direction(DAY_CYCLE_SECONDS * 0.25);
    let night = sun_direction(DAY_CYCLE_SECONDS * 0.75);
    assert!(sunrise.y.abs() < 0.001);
    assert!(sun_direction(1.0).y > sunrise.y);
    assert!(noon.y > 0.99);
    assert!(night.y < -0.99);
    assert!(sunrise.distance(sun_direction(DAY_CYCLE_SECONDS)) < 0.00001);
}

#[test]
fn solar_azimuth_crosses_the_cycle_boundary_without_jumping() {
    let before = sun_direction(DAY_CYCLE_SECONDS - 1.0);
    let sunrise = sun_direction(0.0);
    let after = sun_direction(1.0);
    assert!(
        before.distance(sunrise) < 0.01,
        "sunset-to-sunrise jump: {before:?} -> {sunrise:?}"
    );
    assert!(
        sunrise.distance(after) < 0.01,
        "sunrise step jump: {sunrise:?} -> {after:?}"
    );
    assert!(before.y < 0.0 && after.y > 0.0);
}
