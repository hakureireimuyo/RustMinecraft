use super::*;
use crate::world::{MapKind, terrain::TerrainConfig};
use std::time::{Duration, Instant};

fn flat() -> World {
    World::open_temporary(
        TerrainConfig::from_seed(42).with_height(512),
        MapKind::Superflat,
    )
    .unwrap()
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn fuel(world: &mut World, cell: [i32; 3]) {
    use mc_simulation::{Item, Stack, Transfer};
    for (item, count) in [(Item::Sand, 2), (Item::JungleLog, 1)] {
        world.give(Stack::new(item, count).unwrap()).unwrap();
        world
            .transfer(cell, Transfer::Deposit { index: 0, count })
            .unwrap();
    }
}

#[test]
fn furnace_power_and_overrides_follow_one_machine_without_page_publication() {
    let mut world = flat();
    let page = ChunkPos::new(-1, 0);
    world.stream(page, 0, 0, 16, 16, deadline());
    let cell = [-4, 6, 3];
    let other = [-3, 6, 3];
    let state = block::StateId::from_command("furnace[facing=south]").unwrap();
    for p in [cell, other] {
        world.set_state(p, state).unwrap();
    }
    let mut grid = LocalLights::default();
    let eye = Vec3::new(-4., 7., 5.);
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    let cursor = grid.cursor;
    fuel(&mut world, cell);
    world.advance_simulation(Duration::from_secs(1)).unwrap();
    grid.refresh(&world, eye);
    assert_eq!(grid.pages[&page].len(), 1);
    assert_eq!(grid.cursor, cursor);
    assert!(world.controls.is_powered(cell, state));
    assert!(!world.controls.is_powered(other, state));
    assert_eq!(world.controls.poses().len(), 1);
    world
        .pose_node(cell, "shell", glam::Quat::IDENTITY, Vec3::ZERO, Some(0.25))
        .unwrap();
    assert_eq!(
        world.controls.poses()[&(cell, state, 0)].emission,
        Some(0.25)
    );
    world.set_model_light(cell, "fire", 0.).unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    world.clear_model_controls(cell);
    grid.refresh(&world, eye);
    assert_eq!(grid.pages[&page].len(), 1);
    world.advance_simulation(Duration::from_secs(9)).unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    assert!(world.controls.poses().is_empty());
    assert_eq!(grid.cursor, cursor);
}

#[test]
fn mounted_sources_follow_edits_unload_and_reload() {
    let mut world = flat();
    let page = ChunkPos::new(-1, 0);
    world.stream(page, 0, 0, 16, 16, deadline());
    let count = world.loaded_count();
    let eye = Vec3::new(-0.5, 8., 1.);
    let mut grid = LocalLights::default();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    let p = [-1, 8, 1];
    for mount in ["floor", "west", "east", "north", "south"] {
        let state = block::StateId::from_key(&format!("torch[lit=true,mount={mount}]")).unwrap();
        world.set_state(p, state).unwrap();
        grid.refresh(&world, eye);
        let lights = &grid.pages[&page];
        assert_eq!(lights.len(), 1);
        let local = Vec3::from_slice(&lights[0].position_range) + grid.origin.unwrap().as_vec3()
            - IVec3::from_array(p).as_vec3();
        assert!(local.abs_diff_eq(state.resolve().model.lights[0].position, 1e-5));
        assert!(std::mem::take(&mut grid.dirty));
        grid.refresh(&world, eye + Vec3::Y);
        assert!(!grid.dirty);
    }
    let (bins, _) = grid.pack();
    assert_eq!(bins[((3 * GRID + 3) * GRID + 4) as usize][1], 1);
    assert_eq!(bins[0][1], 0);
    grid.refresh(&world, eye + Vec3::Y * 64.);
    assert!(grid.pages.is_empty());
    grid.refresh(&world, eye);
    assert_eq!(grid.pages.len(), 1);
    assert_eq!(world.loaded_count(), count);
    world.set_model_light(p, "flame", 0.).unwrap();
    world
        .pose_node(p, "body", glam::Quat::IDENTITY, Vec3::ZERO, Some(0.))
        .unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    world.stream(ChunkPos::new(20, 20), 0, 0, 16, 16, deadline());
    assert!(world.controls.nodes.is_empty() && world.controls.lights.is_empty());
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    world.stream(page, 0, 0, 16, 16, deadline());
    grid.refresh(&world, eye);
    assert_eq!(grid.pages.len(), 1);
    world
        .set_state(
            p,
            block::StateId::from_key("torch[lit=false,mount=south]").unwrap(),
        )
        .unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
    world.set_block(p, block::GLOWSTONE).unwrap();
    grid.refresh(&world, eye);
    assert_eq!(grid.pages[&page][0].position_range[3], 15.);
    world
        .set_state(p, block::StateId::from_key("glowstone[lit=false]").unwrap())
        .unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages.is_empty());
}

fn night_scene<const W: u32, const H: u32>() -> (
    crate::gpu::GpuContext,
    crate::render::Renderer,
    World,
    ChunkPos,
) {
    use crate::{
        render::{Renderer, RendererOptions},
        settings::{Air, Settings},
        texture::MaterialLibrary,
    };
    let gpu = crate::gpu::GpuContext::headless(W, H);
    let settings = Settings {
        enhanced_lighting: true,
        shadows: false,
        atmosphere: Air::Clear,
        hiz: false,
        ..Default::default()
    };
    let materials = MaterialLibrary::builtins();
    let mut renderer = Renderer::new(
        &gpu,
        materials,
        &settings,
        RendererOptions {
            greedy: true,
            post: true,
            terrain_seed: 42,
            show_clouds: false,
        },
    );
    renderer.enable_capture(&gpu, W, H);
    renderer.set_time(64800.);
    renderer.freeze_time(true);
    let center = ChunkPos::new(2, 2);
    let mut world = flat();
    world.stream(center, 64, 128, 1024, 1024, deadline());
    (gpu, renderer, world, center)
}

#[test]
#[ignore = "requires a headless graphics adapter"]
fn torches_add_warm_light_at_midnight_without_sun_shadows() {
    use crate::camera::Camera;
    const W: u32 = 800;
    const H: u32 = 450;
    let (mut gpu, mut renderer, mut world, center) = night_scene::<W, H>();
    let camera = Camera::new(Vec3::new(32.5, 9., 38.5), 0., -0.5_f32.atan());
    let mut render = |edits: &[([i32; 3], &str)]| {
        for &(point, key) in edits {
            world
                .set_state(point, block::StateId::from_command(key).unwrap())
                .unwrap();
        }
        let end = deadline();
        let refined = world.stream(center, 64, 128, 1024, 1024, end);
        renderer.update_environment(&world, camera.position);
        renderer.update(&gpu, &world, &refined, center, 64, 64, 128);
        while !renderer
            .clusters
            .values()
            .flatten()
            .any(|m| m.origin == [0; 3])
        {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
            renderer.update(&gpu, &world, &[], center, 64, 64, 128);
        }
        renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
        let (_, _, pixels) = renderer.read_capture(&gpu).unwrap();
        let i = ((H / 2 * W + W / 2) * 4) as usize;
        let ground = [pixels[i], pixels[i + 1], pixels[i + 2]];
        let flame = Vec3::new(31., 6., 32.) + block::info(block::TORCH).model.lights[0].position;
        let ndc = camera.view_proj(W as f32 / H as f32).project_point3(flame);
        let x = ((ndc.x + 1.) * 0.5 * W as f32) as u32;
        let y = ((1. - ndc.y) * 0.5 * H as f32) as u32;
        (ground, pixels[((y * W + x) * 4) as usize])
    };
    let mut sample = |left: &str, right: &str| render(&[([31, 6, 32], left), ([33, 6, 32], right)]);
    let (dark, _) = sample("air", "air");
    let (one, flame) = sample("torch", "air");
    let (two, _) = sample("torch", "torch");
    let (cold, ash) = sample("torch[lit=false,mount=floor]", "air");
    let (removed, _) = sample("air", "air");
    assert!(flame.saturating_sub(ash) > 100, "lit={flame}, cold={ash}");
    assert!(
        one[0].saturating_sub(dark[0]) > 15 && two[0] > one[0] && one[0] > one[2],
        "dark={dark:?}, one={one:?}, two={two:?}"
    );
    assert_eq!(dark, cold);
    assert_eq!(dark, removed);

    // From the ground at x=32.5 to the flame at x=29.5, the segment crosses
    // x=31 at heights 0.13..0.39. Raising the flame three cells reverses the test.
    let low = [29, 6, 32];
    let high = [29, 9, 32];
    let wall = [31, 6, 32];
    let (open, _) = render(&[(low, "torch")]);
    let (blocked, _) = render(&[(wall, "stone")]);
    let (bottom, _) = render(&[(wall, "stone_slab")]);
    let (top, _) = render(&[(wall, "stone_slab[half=top]")]);
    let (restored, _) = render(&[(wall, "air")]);
    let (high_open, _) = render(&[(low, "air"), (high, "torch")]);
    let (high_bottom, _) = render(&[(wall, "stone_slab")]);
    let (high_top, _) = render(&[(wall, "stone_slab[half=top]")]);
    let (glow, _) = render(&[(high, "air"), (wall, "air"), (low, "glowstone")]);
    let (glow_blocked, _) = render(&[(wall, "stone")]);
    let near = [30, 6, 32];
    let (lit, _) = render(&[(wall, "air"), (low, "air"), (near, "torch")]);
    let (clear, _) = render(&[(wall, "glass")]);
    let (red, _) = render(&[(wall, "red_stained_glass")]);
    let (blue, _) = render(&[(wall, "blue_stained_glass")]);
    let (green, _) = render(&[(wall, "green_stained_glass")]);
    let (again, _) = render(&[(wall, "air")]);
    let (glow_red, _) = render(&[(near, "glowstone"), (wall, "red_stained_glass")]);
    let (glow_blue, _) = render(&[(wall, "blue_stained_glass")]);
    assert_eq!(lit, again);
    assert!(lit[0] > clear[0] && clear[0] > dark[0]);
    assert!(red[0] > blue[0] && green[1] > red[1] && blue[2] > red[2]);
    assert!(glow_red[0] > glow_blue[0] && glow_blue[2] > glow_red[2]);
    assert!(
        open[0].saturating_sub(blocked[0]) > 5 && top[0].saturating_sub(bottom[0]) > 5,
        "open={open:?} wall={blocked:?} bottom={bottom:?} top={top:?}"
    );
    assert_eq!(restored, open);
    assert!(
        high_open[0].saturating_sub(high_top[0]) > 5
            && high_bottom[0].saturating_sub(high_top[0]) > 5,
        "open={high_open:?} bottom={high_bottom:?} top={high_top:?}"
    );
    assert!(
        glow[0].saturating_sub(glow_blocked[0]) > 5,
        "glow={glow:?} wall={glow_blocked:?}"
    );
}

#[test]
fn dense_sections_keep_the_nearest_lights_in_bounds() {
    let mut grid = LocalLights::default();
    let sources = (0..=LIMIT)
        .rev()
        .map(|i| Light {
            position_range: [8. + i as f32 / 16., 8., 8., 1.],
            energy_radius: [1.; 4],
        })
        .collect();
    grid.pages.insert(ChunkPos::new(0, 0), sources);
    let (spans, packed) = grid.pack();
    assert_eq!(spans[0], [0, LIMIT as u32]);
    assert_eq!(packed.len(), LIMIT);
    assert_eq!(packed[0].position_range[0], 8.);
    assert!(packed.last().unwrap().position_range[0] < 12.);
}

#[test]
#[ignore = "headless dense local light benchmark"]
fn dense_torch_frames() {
    use crate::camera::Camera;
    const W: u32 = 400;
    const H: u32 = 224;
    let (mut gpu, mut renderer, mut world, center) = night_scene::<W, H>();
    for x in (24..40).step_by(2) {
        for z in (24..40).step_by(2) {
            world.set_block([x, 6, z], block::TORCH).unwrap();
        }
    }
    for walls in [false, true] {
        if walls {
            for (x, id) in [(31, block::STONE), (35, block::RED_STAINED_GLASS)] {
                for z in 25..39 {
                    world.set_block([x, 6, z], id).unwrap();
                }
            }
        }
        let end = deadline();
        let refined = world.stream(center, 64, 128, 1024, 1024, end);
        renderer.update(&gpu, &world, &refined, center, 64, 64, 128);
        while !renderer
            .clusters
            .values()
            .flatten()
            .any(|m| m.origin == [0; 3])
        {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
            renderer.update(&gpu, &world, &[], center, 64, 64, 128);
        }
        for distance in [9., 30.] {
            let camera = Camera::new(
                Vec3::new(32.5, 6. + distance * 0.65, 32.5 + distance),
                0.,
                -0.65_f32.atan(),
            );
            renderer.update_environment(&world, camera.position);
            // A cold field spans several upload budgets. Don't count those frames as steady state.
            let mut reference = Vec::new();
            for frame in 0..64usize.div_ceil(BAKE_BUDGET) {
                renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
                let pixels = renderer.read_capture(&gpu).unwrap().2;
                if frame == 0 {
                    reference = pixels;
                } else {
                    assert!(
                        pixels == reference,
                        "changed during warmup: walls={walls} distance={distance} frame={frame}"
                    );
                }
            }
            for cached in [false, true] {
                let enhanced = renderer.enhanced.as_mut().unwrap();
                let grid = &mut enhanced.local_lights;
                let (_, lights) = grid.pack();
                if cached {
                    grid.occlusion.visibility.reindex(&lights);
                } else {
                    // Keep the same pipeline and lamps; force every slot down the DDA fallback.
                    gpu.queue.write_buffer(
                        &enhanced.visibility_buffer,
                        0,
                        &vec![0; lights.len() * 4],
                    );
                }
                let mut times = Vec::new();
                let mut pixels = Vec::new();
                for frame in 0..9 {
                    let start = Instant::now();
                    renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
                    pixels = renderer.read_capture(&gpu).unwrap().2;
                    if frame >= 2 {
                        times.push(start.elapsed());
                    }
                }
                assert!(
                    pixels == reference,
                    "changed RGBA: walls={walls} distance={distance} cached={cached}"
                );
                times.sort();
                let i = ((H / 2 * W + W / 2) * 4) as usize;
                eprintln!(
                    "64 torches, walls={walls}, distance {distance}, cache={cached}, median {:?}, center {:?}",
                    times[3],
                    &pixels[i..i + 3]
                );
                assert!(pixels[i] > 50, "dense field should illuminate the centre");
            }
        }
    }
}

#[test]
fn node_animation_and_named_lamps_are_local_to_one_instance() {
    use glam::Quat;
    let mut world = flat();
    let page = ChunkPos::new(-1, 0);
    world.stream(page, 0, 0, 16, 16, deadline());
    let cell = [-4, 6, 3];
    let other = [-3, 6, 3];
    let state = block::StateId::default_for(block::TORCH).unwrap();
    for p in [cell, other] {
        world.set_state(p, state).unwrap();
    }
    let mut grid = LocalLights::default();
    let eye = Vec3::new(-3., 7., 3.);
    grid.refresh(&world, eye);
    let original = grid.pages[&page].clone();
    assert_eq!(original.len(), 2);
    let mut cursor = 0;
    let _ = world.published_since(&mut cursor);
    world
        .pose_node(
            cell,
            "body",
            Quat::from_rotation_z(0.3),
            Vec3::Y * 0.05,
            Some(0.),
        )
        .unwrap();
    world.set_model_light(cell, "flame", 0.25).unwrap();
    assert!(world.published_since(&mut cursor).unwrap().next().is_none());
    grid.refresh(&world, eye);
    let moved = &grid.pages[&page];
    assert_eq!(moved[0].energy_radius[0], 0.25);
    assert_ne!(moved[0].position_range, original[0].position_range);
    assert_eq!(moved[1].position_range, original[1].position_range);
    assert_eq!(moved[1].energy_radius, original[1].energy_radius);
    assert_eq!(world.state_at(-4, 6, 3), Some(state));
    assert!(world.set_model_light(cell, "scene-fill", 1.).is_err());
    assert!(world.set_model_light(cell, "flame", f32::NAN).is_err());
    assert!(
        world
            .pose_node(cell, "body", Quat::IDENTITY, Vec3::X, None)
            .is_err()
    );
    world.set_model_light(cell, "flame", 0.).unwrap();
    grid.refresh(&world, eye);
    assert_eq!(grid.pages[&page].len(), 1);
    world.clear_model_controls(cell);
    grid.refresh(&world, eye);
    assert!(grid.pages[&page] == original);
    world.set_model_light(cell, "flame", 0.).unwrap();
    world.set_block(other, block::AIR).unwrap();
    assert_eq!(world.controls.lights.len(), 1);
    world.set_state(other, state).unwrap();
    world.set_block(cell, block::AIR).unwrap();
    world.set_state(cell, state).unwrap();
    grid.refresh(&world, eye);
    assert!(grid.pages[&page] == original);
}

#[test]
#[ignore = "requires a headless graphics adapter"]
fn furnace_gpu_reuses_geometry_for_ignition_panel_and_extinction() {
    use crate::{
        camera::Camera,
        creative::{Inventory, Panel},
        ui::{UiFrame, inventory::View},
    };
    const W: u32 = 800;
    const H: u32 = 450;
    let (mut gpu, mut renderer, mut world, center) = night_scene::<W, H>();
    let cell = [32, 6, 32];
    world
        .set_state(
            cell,
            block::StateId::from_command("furnace[facing=south]").unwrap(),
        )
        .unwrap();
    let camera = Camera::new(Vec3::new(32.5, 7., 35.), 0., -0.2);
    let end = deadline();
    let refined = world.stream(center, 64, 128, 1024, 1024, end);
    renderer.update(&gpu, &world, &refined, center, 64, 64, 128);
    while !renderer
        .clusters
        .values()
        .flatten()
        .any(|m| m.origin == [0; 3])
    {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
        renderer.update(&gpu, &world, &[], center, 64, 64, 128);
    }
    let inventory = Inventory {
        panel: Panel::Furnace(cell),
        ..Default::default()
    };
    let dir = std::path::Path::new("target/furnace-study");
    std::fs::create_dir_all(dir).unwrap();
    let mut render = |world: &World, label: &str| {
        renderer.update_environment(world, camera.position);
        renderer.render(
            &mut gpu,
            &camera,
            UiFrame {
                inventory: (label == "panel").then(|| View {
                    inventory: &inventory,
                    cursor: None,
                    furnace: Some((world.bag(), world.furnace(cell).unwrap())),
                }),
                ..Default::default()
            },
        );
        let (_, _, pixels) = renderer.read_capture(&gpu).unwrap();
        image::save_buffer(
            dir.join(format!("{label}.png")),
            &pixels,
            W,
            H,
            image::ColorType::Rgba8,
        )
        .unwrap();
        pixels
    };
    let cold = render(&world, "cold");
    fuel(&mut world, cell);
    world.advance_simulation(Duration::from_secs(7)).unwrap();
    let hot = render(&world, "hot");
    let panel = render(&world, "panel");
    world.set_model_light(cell, "fire", 0.).unwrap();
    let mask = render(&world, "mask");
    world.clear_model_controls(cell);
    world.advance_simulation(Duration::from_secs(3)).unwrap();
    let out = render(&world, "out");
    let changed = |a: &[u8], b: &[u8]| {
        a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(a, b)| {
                a[..3]
                    .iter()
                    .zip(b.iter())
                    .any(|(x, y)| x.abs_diff(*y) > 10)
            })
            .count()
    };
    eprintln!(
        "furnace pixels changed: mask={} lamp={} panel={} extinguished={}",
        changed(&cold, &mask),
        changed(&mask, &hot),
        changed(&hot, &panel),
        changed(&cold, &out)
    );
    assert!(changed(&cold, &mask) > 10);
    assert!(changed(&mask, &hot) > 10);
    assert!(changed(&hot, &panel) > 100);
    assert_eq!(changed(&cold, &out), 0);
}

#[test]
#[ignore = "requires a headless graphics adapter"]
fn gpu_pose_and_mask_change_without_resubmitting_the_chunk() {
    use crate::camera::Camera;
    use glam::Quat;
    let (mut gpu, mut renderer, mut world, center) = night_scene::<400, 224>();
    let cell = [32, 6, 32];
    world.set_block(cell, block::TORCH).unwrap();
    world.set_model_light(cell, "flame", 0.).unwrap();
    let camera = Camera::new(Vec3::new(32.5, 7., 35.), 0., -0.15);
    let end = deadline();
    let refined = world.stream(center, 64, 128, 1024, 1024, end);
    renderer.update(&gpu, &world, &refined, center, 64, 64, 128);
    while !renderer
        .clusters
        .values()
        .flatten()
        .any(|m| m.origin == [0; 3])
    {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
        renderer.update(&gpu, &world, &[], center, 64, 64, 128);
    }
    let mut render = |world: &World| {
        renderer.update_environment(world, camera.position);
        renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
        renderer.read_capture(&gpu).unwrap().2
    };
    let lit = render(&world);
    world
        .pose_node(cell, "body", Quat::IDENTITY, Vec3::ZERO, Some(0.))
        .unwrap();
    let cold = render(&world);
    let changed = |a: &[u8], b: &[u8]| {
        a.iter()
            .zip(b)
            .filter(|(a, b)| a.abs_diff(**b) > 40)
            .count()
    };
    assert!(changed(&lit, &cold) > 10);
    world
        .pose_node(
            cell,
            "body",
            Quat::from_rotation_z(0.4),
            Vec3::Y * 0.05,
            Some(1.),
        )
        .unwrap();
    assert!(changed(&lit, &render(&world)) > 10);
    world
        .pose_node(cell, "body", Quat::IDENTITY, Vec3::ZERO, None)
        .unwrap();
    assert_eq!(changed(&lit, &render(&world)), 0);
}
