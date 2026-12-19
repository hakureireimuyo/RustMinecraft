    use super::*;

    #[test]
    #[ignore = "release-mode Hi-Z classification benchmark"]
    fn classification_benchmark() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let size = (1280, 720);
        let vp = camera.view_proj(1280.0 / 720.0);
        let tiles = (0..160 * 90)
            .map(|i| {
                let depth = if (i % 160) / 21 % 3 == 1 && i / 160 < 65 {
                    1.0
                } else {
                    vp.project_point3(-Vec3::Z * (8 + i / 160 / 20 * 8) as f32)
                        .z
                };
                [depth; 2]
            })
            .collect();
        let levels = pyramid(160, 90, tiles);
        let boxes: Vec<_> = (0..4096)
            .map(|i| {
                let z = (30 + (i * 67) % 400) as f32;
                let p = Vec3::new(
                    ((i % 64) as f32 / 32.0 - 1.0) * z,
                    ((i / 64) as f32 / 48.0 - 0.66) * z,
                    -z,
                );
                (p, p + Vec3::splat(4.0))
            })
            .collect();
        let cone = SightCone::new(&camera, size.1);
        let mut times = [0.0; 21];
        let mut hidden = 0;
        for time in &mut times {
            let start = Instant::now();
            hidden = std::hint::black_box(&boxes)
                .iter()
                .filter(|&&(lo, hi)| {
                    hidden_radius_squared(&levels, size, vp, lo, hi, cone).is_some()
                })
                .count();
            std::hint::black_box(hidden);
            *time = start.elapsed().as_secs_f64() * 1000.0;
        }
        times.sort_by(f64::total_cmp);
        println!("4096 sections, median {:.3} ms, {hidden} hidden", times[10]);
    }

    #[test]
    fn jump_and_descent_reserve_openings_on_both_sides_of_the_sightline() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.fov_y = std::f32::consts::FRAC_PI_2;
        let vp = camera.view_proj(1.0);
        let wall = vp.project_point3(-Vec3::Z * 8.0).z;
        let cone = SightCone::new(&camera, 256);
        let classify = |tiles, cone| {
            hidden_radius_squared(
                &pyramid(32, 32, tiles),
                (256, 256),
                vp,
                Vec3::new(-0.2, -0.2, -33.0),
                Vec3::new(0.2, 0.2, -32.0),
                cone,
            )
        };
        let r2 = classify(vec![[wall; 2]; 32 * 32], cone).unwrap();
        let id = [[0; 3]; 2];
        for row in [14, 17] {
            let mut tiles = vec![[wall; 2]; 32 * 32];
            tiles[row * 32..(row + 1) * 32].fill([1.0; 2]);
            let edge_r2 = classify(tiles, cone).expect("the cave floor itself is behind the wall");
            assert!(edge_r2 < r2);
            let snapshot = Snapshot {
                eye: Vec3::ZERO,
                radii_squared: HashMap::from([(id, edge_r2)]),
                classify_ms: 0.0,
                camera: None,
                geometry_generation: 0,
            };
            assert!(snapshot.hides(&id, 0.0));
            for y in [-1.3, 1.3] {
                assert!(!snapshot.hides(&id, snapshot.displacement_squared(Vec3::Y * y)));
            }
        }
        let snapshot = Snapshot {
            eye: Vec3::ZERO,
            radii_squared: HashMap::from([(id, r2)]),
            classify_ms: 0.0,
            camera: None,
            geometry_generation: 0,
        };
        for axis in [Vec3::Y, -Vec3::Y, Vec3::X, Vec3::Z] {
            assert!(snapshot.hides(&id, snapshot.displacement_squared(axis * 0.1)));
            assert!(!snapshot.hides(&id, snapshot.displacement_squared(axis * 1.3)));
        }
    }

    #[test]
    fn snapshot_is_bound_to_camera_projection_and_geometry_generation() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let viewport = (1280, 720);
        let snapshot = Snapshot {
            eye: camera.position,
            radii_squared: HashMap::from([([[0; 3]; 2], 1.0)]),
            classify_ms: 0.0,
            camera: Some(CameraBinding::new(&camera, viewport)),
            geometry_generation: 7,
        };
        assert!(snapshot.matches(&camera, viewport, 7));
        assert!(snapshot.hides(&[[0; 3]; 2], 0.0));

        let mut changed_fov = camera.clone();
        changed_fov.fov_y += 0.1;
        assert!(!snapshot.matches(&changed_fov, viewport, 7));
        let mut changed_clip = camera.clone();
        changed_clip.zfar += 1.0;
        assert!(!snapshot.matches(&changed_clip, viewport, 7));
        assert!(!snapshot.matches(&camera, (1920, 1080), 7));
        assert!(!snapshot.matches(&camera, viewport, 8));
    }

    #[test]
    fn free_observer_depth_is_classified_by_the_same_current_camera() {
        let free = Camera::new(Vec3::new(20.0, 10.0, 0.0), 0.0, 0.0);
        let player = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let size = (160, 90);
        let aspect = size.0 as f32 / size.1 as f32;
        let vp = free.view_proj_relative(free.anchor(), aspect);
        let wall = vp.project_point3(Vec3::new(0.0, 0.0, -16.0)).z;
        let tiles = vec![[wall; 2]; 20 * 12];
        let levels = pyramid(20, 12, tiles);
        let min = Vec3::new(-0.5, -0.5, -32.0);
        let max = Vec3::new(0.5, 0.5, -31.0);
        let cone = SightCone::new(&free, size.1);
        let r2 = hidden_radius_squared(&levels, size, vp, min, max, cone)
            .expect("the box behind the wall is occluded from the free camera");
        let snapshot = Snapshot {
            eye: free.position,
            radii_squared: HashMap::from([([[-32, 0, -32], [-31, 1, -31]], r2)]),
            classify_ms: 0.0,
            camera: Some(CameraBinding::new(&free, size)),
            geometry_generation: 3,
        };
        assert!(snapshot.matches(&free, size, 3));
        assert!(snapshot.hides(&[[-32, 0, -32], [-31, 1, -31]], 0.0));

        // 原第一人称投影与这张深度图不对应，不能再参与游离视角的遮挡判定。
        let player_vp = player.view_proj_relative(free.anchor(), aspect);
        assert_ne!(player_vp, vp);
        let player_r2 = hidden_radius_squared(&levels, size, player_vp, min, max, cone);
        assert_ne!(player_r2, Some(r2));
    }

    #[test]
    fn cave_opening_only_exposes_sections_whose_tiles_overlap_it() {
        let mut tiles = vec![[0.25; 2]; 17 * 11];
        for row in tiles.chunks_exact_mut(17) {
            row[12..].fill([1.0; 2]);
        }
        let levels = pyramid(17, 11, tiles);
        let check = |x| {
            hidden_radius_squared(
                &levels,
                (136, 88),
                Mat4::IDENTITY,
                Vec3::new(-0.4, -0.5, 0.6),
                Vec3::new(x, 0.5, 0.7),
                SightCone::new(&Camera::default(), 88),
            )
            .is_some()
        };
        assert!(check(0.35));
        assert!(!check(0.45));
    }

    #[test]
    fn stacked_sections_can_have_different_visibility() {
        let mut tiles = vec![[0.25; 2]; 9 * 9];
        tiles[..9 * 4].fill([1.0; 2]);
        let levels = pyramid(9, 9, tiles);
        let check = |y, z| {
            hidden_radius_squared(
                &levels,
                (65, 65),
                Mat4::IDENTITY,
                Vec3::new(-0.2, y, z),
                Vec3::new(0.2, y + 0.4, 0.9),
                SightCone {
                    tan_half_angle: 0.0,
                    ..SightCone::new(&Camera::default(), 65)
                },
            )
            .is_some()
        };
        assert!(check(-0.8, 0.5));
        assert!(!check(0.4, 0.5));
        assert!(!check(-0.8, 0.25));
        assert!(!check(-0.8, -0.1));
    }

    #[test]
    #[ignore = "requires a compute-capable GPU adapter"]
    fn gpu_depth_capture_returns_visibility_without_a_window() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let size = (65, 49);
        let depth = super::super::create_depth_view(&device, size.0, size.1);
        let mut hiz = HiZ::new(&device, &depth, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        let camera = crate::camera::Camera::new(Vec3::ZERO, 0.0, 0.0);
        let projection = camera.projection(size.0 as f32 / size.1 as f32);
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(projection.project_point3(-Vec3::Z * 32.0).z),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
        let start = Instant::now();
        assert!(hiz.prepare(start));
        hiz.capture(
            &mut encoder,
            projection,
            &camera,
            Vec3::ZERO,
            7,
            None,
            vec![
                (
                    [[-8, -8, -80], [8, 8, -64]],
                    Vec3::new(-8.0, -8.0, -80.0),
                    Vec3::new(8.0, 8.0, -64.0),
                ),
                (
                    [[-8, -8, -24], [8, 8, -8]],
                    Vec3::new(-8.0, -8.0, -24.0),
                    Vec3::new(8.0, 8.0, -8.0),
                ),
                (
                    [[48, -8, -80], [64, 8, -64]],
                    Vec3::new(48.0, -8.0, -80.0),
                    Vec3::new(64.0, 8.0, -64.0),
                ),
            ],
        );
        // Even after the next deadline, an unfinished capture is never duplicated.
        assert!(hiz.next >= start + Duration::from_millis(500));
        assert!(!hiz.prepare(hiz.next));
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let timeout = Instant::now() + Duration::from_secs(5);
        while hiz.pending.is_some() {
            assert!(Instant::now() < timeout);
            assert!(!hiz.prepare(hiz.next - Duration::from_millis(1)));
            std::thread::yield_now();
        }
        assert!(hiz.hidden().hides(&[[-8, -8, -80], [8, 8, -64]], 0.0));
        assert_eq!(hiz.hidden().radii_squared.len(), 1);
        assert!(hiz.prepare(hiz.next));
    }
