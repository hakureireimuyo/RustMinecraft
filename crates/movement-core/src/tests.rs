use super::*;

/// Same fallbacks as a game world before its first page arrives.
struct Unloaded;
impl CollisionWorld for Unloaded {
    fn object_at(&self, _: Cell) -> Option<Object> {
        None
    }
    fn state_at(&self, _: i32, _: i32, _: i32) -> Option<block::StateId> {
        None
    }
    fn block_at(&self, _: i32, _: i32, _: i32) -> block::BlockId {
        block::AIR
    }
}

#[test]
fn vanilla_elytra_uses_look_steering_without_roll_or_a_d_strafe() {
    let world = Unloaded;
    let mut camera = Camera::new(Vec3::Y * 100.0, 0.0, 0.0);
    let facing = camera.forward();
    let mut movement = Movement::Glide(Elytra::open(&camera, facing * 16.0));

    for _ in 0..16 {
        movement.advance(&mut camera, Vec3::X, 8.0, false, 0.05, &world);
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!(camera.forward().distance(facing) < 1e-5);
    }
    let Movement::Glide(glider) = &movement else {
        panic!("elytra should remain open in open air");
    };
    assert!(
        glider.velocity.x.abs() < 1e-5,
        "A/D must not bank or strafe the elytra"
    );
    assert!(glider.velocity.z < -0.4);
}

#[test]
fn looking_turns_glide_velocity_and_a_sharp_turn_costs_speed() {
    let world = Unloaded;
    let mut camera = Camera::new(Vec3::Y * 200.0, 0.0, 0.0);
    let mut glider = Elytra::open(&camera, camera.forward() * 50.0);
    for _ in 0..4 {
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    }
    let before = glider.velocity.x.hypot(glider.velocity.z);

    camera.yaw = std::f32::consts::FRAC_PI_2;
    glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    assert!(glider.velocity.x > 0.0 && glider.velocity.z < 0.0);
    let after = glider.velocity.x.hypot(glider.velocity.z);
    assert!(
        after < before * 0.93,
        "a 90 degree turn should bleed momentum"
    );

    for _ in 0..40 {
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    }
    assert!(glider.velocity.x > glider.velocity.z.abs());
}

#[test]
fn dive_builds_speed_and_pull_up_trades_it_for_altitude() {
    let world = Unloaded;
    let mut camera = Camera::new(Vec3::Y * 1200.0, 0.0, -0.8);
    let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
    for _ in 0..80 {
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    }
    let dive = glider.velocity();
    assert!(dive.y < 0.0 && dive.length() > 25.0);

    camera.pitch = 0.6;
    for _ in 0..30 {
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    }
    let climb = glider.velocity();
    assert!(
        climb.y > 0.0 && climb.length() < dive.length(),
        "dive={dive:?} climb={climb:?}"
    );
}

#[test]
fn level_cruise_converges_to_vanilla_speed_and_sink_rate() {
    let world = Unloaded;
    let mut camera = Camera::new(Vec3::Y * 400.0, 0.0, 0.0);
    let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
    for _ in 0..400 {
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
    }
    let speed = glider.velocity();
    let horizontal = speed.x.hypot(speed.z);
    assert!(
        (27.0..33.0).contains(&horizontal),
        "horizontal speed {horizontal}"
    );
    assert!(
        (-3.4..-2.6).contains(&speed.y),
        "vertical speed {}",
        speed.y
    );
}

#[test]
fn twenty_tick_elytra_simulation_is_frame_rate_independent() {
    let world = Unloaded;
    let fly = |fps: usize| {
        let mut camera = Camera::new(Vec3::new(0.0, 1200.0, 0.0), 0.0, -0.25);
        let mut glider = Elytra::open(&camera, camera.forward() * 18.0);
        for frame in 0..2 * fps {
            if frame == fps / 2 {
                camera.pitch = 0.25;
            }
            glider
                .advance(&mut camera, 1.0 / fps as f32, &world)
                .unwrap();
        }
        glider.tick_position
    };
    assert!(fly(30).distance(fly(120)) < 0.5);
}

#[test]
fn walking_off_a_ledge_allows_immediate_space_deploy_or_double_tap_flight() {
    let mut camera = Camera::default();
    let world = Unloaded;
    let mut movement = Movement::Walk(Walker::from_glide(&mut camera, &world, Contact::Ground));
    movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
    let now = Instant::now();
    movement.tap_space(&mut camera, now);
    assert!(matches!(movement, Movement::Glide(_)));
    movement.tap_space(&mut camera, now + Duration::from_millis(150));
    assert!(matches!(movement, Movement::Free));
}

#[test]
fn sustained_dive_reaches_vanilla_like_terminal_speed_without_exploding() {
    let world = Unloaded;
    for fps in [30, 144] {
        let mut camera = Camera::new(Vec3::Y * 1200.0, 0.0, -0.94);
        let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
        for _ in 0..10 * fps {
            glider
                .advance(&mut camera, 1.0 / fps as f32, &world)
                .unwrap();
        }
        let speed = glider.velocity().length();
        assert!((55.0..85.0).contains(&speed), "dive speed {speed}");
    }
}
