//! Exercise the play session and GPU upload path without creating a window.
use super::*;
use crate::world::{block, state::WorldState};

struct TestWorld(String);
impl Drop for TestWorld {
    fn drop(&mut self) {
        let _ = WorldSpec::delete(&self.0);
    }
}

#[test]
fn block_commands_and_inspection_work_before_graphics_initialization() {
    let mut app = App::new(Launch {
        entry: Entry::World,
        map: MapKind::Superflat,
        height: 512,
        ..Launch::default()
    });
    assert!(app.graphics.is_none());
    let set = crate::command::parse("/setblock 0 7 0 furnace[facing=east]").unwrap();
    assert_eq!(app.run_command(set), "CHUNK NOT ACTIVE");
    app.world.stream(
        ChunkPos::new(0, 0),
        0,
        0,
        16,
        16,
        Instant::now() + Duration::from_secs(10),
    );
    assert_eq!(app.run_command(set), "BLOCK UPDATED");
    assert_eq!(app.run_command(set), "BLOCK UNCHANGED");
    app.camera = Camera::new(glam::Vec3::new(0.5, 7.5, 3.5), 0., 0.);
    assert_eq!(
        app.run_command(crate::command::Command::Inspect),
        "0 7 0 FURNACE[FACING=EAST]"
    );
    let door = crate::command::parse("/setblock 0 6 0 door[facing=north,open=false]").unwrap();
    assert_eq!(app.run_command(door), "OCCUPIED CELLS");
    assert_eq!(
        app.run_command(crate::command::parse("/setblock 0 7 0 air").unwrap()),
        "BLOCK UPDATED"
    );
    assert_eq!(app.run_command(door), "BLOCK UPDATED");
    assert_eq!(
        app.run_command(crate::command::Command::Inspect),
        "0 6 0 DOOR[FACING=NORTH,OPEN=FALSE]"
    );
    assert!(crate::command::parse("/setblock 0 7 0 door[part=0_1_0]").is_err());
    assert_eq!(
        app.run_command(crate::command::Command::TimeQuery),
        "RENDERER NOT READY"
    );
}

#[test]
fn furnace_panel_and_fixed_steps_replay_identically_without_a_renderer() {
    use crate::{command::parse, creative::Panel};
    use simulation::{Item, Slot, Stack};
    let cell = [0, 7, 0];
    let mut expected = None;
    for fps in [1, 30, 144] {
        let mut app = App::new(Launch {
            entry: Entry::World,
            map: MapKind::Superflat,
            height: 512,
            ..Default::default()
        });
        app.world.stream(
            ChunkPos::new(0, 0),
            0,
            0,
            16,
            16,
            Instant::now() + Duration::from_secs(10),
        );
        assert_eq!(
            app.run_command(parse("/setblock 0 7 0 furnace").unwrap()),
            "BLOCK UPDATED"
        );
        assert_eq!(app.run_command(parse("/give sand 2").unwrap()), "1 SAND X2");
        assert_eq!(
            app.run_command(parse("/give jungle_log 1").unwrap()),
            "1 SAND X2   2 JUNGLE_LOG X1"
        );
        app.camera = Camera::new(glam::Vec3::new(0.5, 7.5, 3.5), 0., 0.);
        app.loading = None;
        app.build_click(MouseButton::Right);
        assert_eq!(app.inventory.panel, Panel::Furnace(cell));
        app.furnace_click(cell, (600, 390), (60., 255.), true);
        app.furnace_click(cell, (600, 390), (120., 255.), false);
        assert_eq!(app.world.bag(), Default::default());
        app.menu_open = true;
        app.update_machines(Duration::from_secs(30));
        app.menu_open = false;
        app.free.toggle(&app.camera);
        app.update_machines(Duration::from_secs(30));
        app.free.toggle(&app.camera);
        assert_eq!(app.world.furnace(cell).unwrap().burn(), 0);
        let mut last = Duration::ZERO;
        for frame in 1..=fps * 7 {
            let t = Duration::from_nanos(frame * 1_000_000_000 / fps);
            app.update_machines(t - last);
            last = t;
        }
        let f = app.world.furnace(cell).unwrap();
        assert_eq!(f.burn(), 60);
        assert_eq!(f.cook(), 40);
        assert_eq!(
            f.stack(Slot::Output),
            Some(Stack::new(Item::Glass, 1).unwrap())
        );
        app.furnace_click(cell, (600, 390), (540., 129.), true);
        let snapshot = (app.world.bag(), app.world.furnace(cell).unwrap());
        assert_eq!(*expected.get_or_insert(snapshot), snapshot);
        assert!(app.build_key(PhysicalKey::Code(KeyCode::Escape)));
        assert_eq!(app.inventory.panel, Panel::Closed);
        assert_eq!(app.run_command(parse("/bag").unwrap()), "1 GLASS X1");
        assert_eq!(
            app.run_command(parse("/discard 1 2").unwrap()),
            "NOT ENOUGH ITEMS"
        );
        assert!(
            app.run_command(parse("/discard 1 1").unwrap())
                .starts_with("BAG EMPTY")
        );
    }
}

#[test]
#[ignore = "requires a headless graphics adapter, builds the default spawn region"]
fn saved_play_spawn_edit_move_reopen() -> Result<(), Box<dyn std::error::Error>> {
    let log = diag::init(true).ok_or("无法启动运行日志")?;
    let name = format!("play-smoke-{:016x}", getrandom::u64()?);
    let spec = WorldSpec {
        seed: Some(42),
        ..Default::default()
    };
    spec.save(&name, false)?;
    let _cleanup = TestWorld(name.clone());
    let mut gpu = GpuContext::headless(256, 144);
    let materials = crate::texture::MaterialLibrary::builtins();
    let point = [0, i32::from(spec.height) - 8, 206];
    let mut expected_pixel = None;
    for reopen in [false, true] {
        let settings = Settings {
            enhanced_lighting: reopen,
            ..Settings::default()
        };
        let launch = launch_for_world(name.clone(), WorldSpec::load(&name)?)?;
        let mut loading = LoadingState::new(launch);
        let session = prepare_session(&loading.take_launch(), &settings)?;
        assert_eq!(session.save_name.as_ref(), Some(&name));
        assert_eq!(session.resume_elapsed, Some(if reopen { 123. } else { 0. }));
        let mut world = session.world;
        let mut camera = session.camera;
        let start = Instant::now();
        while !loading.advance_terrain(&mut world, &camera, &settings)? {
            assert_eq!(world.tile_scheduler().published_len(), 0);
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{:?}",
                world.stream_stats()
            );
            std::thread::yield_now();
        }
        let terrain_time = start.elapsed();
        assert_eq!(world.pending_count(), 0);
        assert_eq!(world.stream_stats().io_in_flight, 0);
        let mut renderer = Renderer::new(
            &gpu,
            materials.clone(),
            &settings,
            crate::render::RendererOptions {
                greedy: true,
                post: false,
                terrain_seed: 42,
                show_clouds: false,
            },
        );
        renderer.enable_capture(&gpu, 256, 144);
        renderer.set_clock_running(false);
        let elapsed = session.resume_elapsed.unwrap();
        renderer.restore_elapsed_time(elapsed);
        let mut waited_for_lod = false;
        while !loading.advance_scene(&mut world, &mut camera, &mut renderer, &mut gpu)? {
            let tiles = world.tile_scheduler();
            waited_for_lod |= renderer.near_meshes_settled() && tiles.pending_count() > 0;
            assert_eq!(renderer.elapsed_time(), elapsed);
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{} {:?} {:?}",
                loading.view().status,
                tiles.convergence_status(4),
                renderer.frame_coverage(&world, chunk_of(&camera))
            );
            std::thread::yield_now();
        }
        assert!(waited_for_lod);
        assert!(renderer.frame_resources_ready(&world));
        let lod = world.tile_scheduler().convergence_status(0);
        let coverage = renderer.frame_coverage(&world, chunk_of(&camera));
        assert!(lod.settled && coverage.complete());
        // 第一帧切回普通流式预算时，静止相机应沿用刚才的完整几何。
        let center = chunk_of(&camera);
        let budget = FrameBudget::for_elapsed(1.0 / 60.0);
        let detail = settings.detail_blocks();
        let distance = settings.distance_blocks();
        let refined = world.advance_stream(
            center,
            detail,
            distance,
            budget.full,
            budget.surface,
            Instant::now() + STREAM_TIME_BUDGET,
        );
        assert!(refined.is_empty());
        let far = update_view_distance(&mut camera, renderer.layout(), world.height());
        renderer.advance_vegetation(&mut world, camera.position, far);
        renderer.update(
            &gpu,
            &world,
            &refined,
            center,
            budget.mesh,
            detail,
            distance,
        );
        renderer.update_tiles(&gpu, &mut world, &camera, far);
        assert!(renderer.near_meshes_settled() && renderer.frame_resources_ready(&world));
        assert_eq!(
            renderer.frame_coverage(&world, center).generation,
            coverage.generation
        );
        assert!(
            renderer
                .prepare_vegetation(&world, camera.position)
                .is_none()
        );
        let memory = renderer.memory_usage();
        eprintln!(
            "reopen={reopen} terrain={terrain_time:?} first_frame={:?} full={} clusters={} lod={}/{} tiles={} tile_bytes={} {coverage:?}",
            start.elapsed(),
            world.full_count(),
            renderer.geometry_totals().clusters,
            lod.ready,
            lod.desired,
            memory.far_tiles,
            memory.gpu_tile_bytes
        );
        // 读档验证使用真实时刻。编辑前后比较切回同一光照、同一太阳高度。
        renderer.apply_settings(&gpu, &Settings::default());
        renderer.freeze_time(true);
        renderer.set_time(crate::render::clock::CAPTURE_TIME_SECONDS);
        renderer.update_environment(&world, camera.position);
        diag::snapshot(&world, &renderer, &camera);
        diag::report();
        assert!(renderer.geometry_totals().vertices > 0);
        let stats = world.stream_stats();
        let full = world.full_count() as u64;
        assert_eq!(
            (stats.cache_hits, stats.cache_misses),
            if reopen { (full, 0) } else { (0, full) }
        );
        camera = Camera::new(glam::Vec3::new(0.5, point[1] as f32 + 0.5, 210.5), 0., 0.);
        let pixel = |renderer: &Renderer, gpu: &GpuContext| -> Result<[u8; 4], String> {
            let (w, h, rgba) = renderer.read_capture(gpu)?;
            let i = ((h / 2 * w + w / 2) * 4) as usize;
            Ok(rgba[i..i + 4].try_into().unwrap())
        };
        for open in [true, false] {
            let inventory = crate::creative::Inventory {
                panel: if open {
                    crate::creative::Panel::Creative
                } else {
                    crate::creative::Panel::Closed
                },
                ..Default::default()
            };
            renderer.render(
                &mut gpu,
                &camera,
                crate::ui::UiFrame {
                    inventory: Some(crate::ui::inventory::View {
                        inventory: &inventory,
                        cursor: None,
                        furnace: None,
                    }),
                    ..Default::default()
                },
            );
        }
        renderer.render(&mut gpu, &camera, Default::default());
        let before = pixel(&renderer, &gpu)?;
        if reopen {
            assert_eq!(
                world.block_at(point[0], point[1], point[2]),
                block::GLOWSTONE
            );
            assert_eq!(Some(before), expected_pixel);
            assert_eq!(
                world
                    .state_at(-1, point[1], point[2])
                    .unwrap()
                    .resolve()
                    .key,
                "torch[lit=true,mount=east]"
            );
            break;
        }
        assert_eq!(world.block_at(0, point[1], 206), block::AIR);
        let mut inventory = crate::creative::Inventory {
            selected: 6,
            ..Default::default()
        };
        assert!(world.set_block([0, point[1], point[2] - 1], block::STONE)?);
        assert!(inventory.interact(
            &mut world,
            &Movement::Free,
            camera.position,
            camera.forward(),
            crate::creative::Action::Place
        )?);
        assert_eq!(world.block_at(0, point[1], 206), block::GLOWSTONE);
        assert!(world.set_block([1, point[1], point[2]], block::STONE_SLAB)?);
        assert!(world.set_state(
            [-1, point[1], point[2]],
            block::StateId::from_key("torch[lit=true,mount=east]").unwrap()
        )?);
        // Stop at the edited block, fly past the full-resolution radius and return.
        for x in [0., 384., 0.] {
            camera.position.x = x + 0.5;
            let center = chunk_of(&camera);
            let start = Instant::now();
            loop {
                let refined = world.advance_stream(
                    center,
                    32,
                    256,
                    32,
                    64,
                    Instant::now() + STREAM_TIME_BUDGET,
                );
                assert_eq!(world.storage_error, None);
                renderer.update(&gpu, &world, &refined, center, 16, 32, 256);
                renderer.update_tiles(&gpu, &mut world, &camera, 1024.);
                assert_eq!(world.tile_scheduler().storage_error, None);
                renderer.render(&mut gpu, &camera, Default::default());
                assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "x={x} {:?}",
                    world.stream_stats()
                );
                if world.pending_count() == 0
                    && renderer.cluster_region_progress(center, 0) == (1, 1)
                    && world.tile_scheduler().published_len() > 0
                {
                    break;
                }
            }
            diag::snapshot(&world, &renderer, &camera);
            diag::report();
            if x == 0. {
                let after = pixel(&renderer, &gpu)?;
                assert_eq!(
                    world.block_at(point[0], point[1], point[2]),
                    block::GLOWSTONE
                );
                assert_ne!(before, after);
                assert_eq!(*expected_pixel.get_or_insert(after), after);
            } else {
                assert!(
                    world
                        .chunk(ChunkPos::from_block(point[0], point[2]))
                        .is_none()
                );
            }
            eprintln!(
                "x={x} elapsed={:?} pixel={expected_pixel:?}",
                start.elapsed()
            );
        }
        world.save_progress(WorldState {
            elapsed_seconds: 123.,
        })?;
    }
    let path = log.path.clone();
    drop(log);
    let text = std::fs::read_to_string(path)?;
    for marker in [
        "FULL_GEN=",
        "DB_ACCESS=",
        "block committed",
        "save elapsed_s=123.00",
        "database opened elapsed_s=123.00",
        "end dropped=0",
    ] {
        assert!(text.contains(marker), "missing runtime event {marker}");
    }
    Ok(())
}
