use super::*;
use crate::world::{MapKind, block, terrain::TerrainConfig};
use std::time::{Duration, Instant};

fn flat() -> World {
    let mut world = World::open_temporary(
        TerrainConfig::from_seed(42).with_height(512),
        MapKind::Superflat,
    )
    .unwrap();
    world.stream(
        ChunkPos::new(0, 0),
        0,
        0,
        16,
        16,
        Instant::now() + Duration::from_secs(10),
    );
    world
}

#[test]
fn near_glass_updates_on_edits_and_section_changes_only() {
    let mut world = flat();
    let count = world.loaded_count();
    let mut grid = Volume::default();
    let eye = Vec3::new(-0.5, 6., 0.);
    let p = [-1, 15, 0];
    grid.refresh(&world, eye);
    assert!(!grid.active());
    assert!(grid.cells.is_empty());
    for (id, tint) in [
        (block::GLASS, 4),
        (block::RED_STAINED_GLASS, 1),
        (block::BLUE_STAINED_GLASS, 3),
    ] {
        world.set_block(p, id).unwrap();
        grid.refresh(&world, eye);
        let header = grid.pending.take().unwrap();
        assert_eq!(header.origin, [-48, -32, -32, 80]);
        assert_eq!(header.lo, [47, 47, 32, 0]);
        assert_eq!(header.hi, [48, 48, 33, 0]);
        assert_eq!(
            grid.cells
                .iter()
                .copied()
                .filter(|&v| v != 0)
                .collect::<Vec<_>>(),
            [tint << 21]
        );
        grid.refresh(&world, eye + Vec3::Y);
        assert!(grid.pending.is_none());
    }
    grid.refresh(&world, eye + Vec3::Y * 64.);
    assert!(!grid.active());
    grid.refresh(&world, eye);
    assert!(grid.active());
    world.set_block(p, block::AIR).unwrap();
    grid.refresh(&world, eye);
    assert!(!grid.active());
    assert!(grid.cells.iter().all(|&word| word == 0));
    assert_eq!(world.loaded_count(), count);
    world.set_block(p, block::GREEN_STAINED_GLASS).unwrap();
    grid.refresh(&world, eye);
    assert!(grid.active());
    world.unload_outside(ChunkPos::new(20, 20), 16);
    grid.refresh(&world, eye);
    assert!(!grid.active());
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn gpu_glass_integrates_only_the_intersected_thickness() {
    let mut world = flat();
    for (p, id) in [
        ([0, 8, 0], block::RED_STAINED_GLASS),
        ([0, 9, 0], block::BLUE_STAINED_GLASS),
        ([1, 8, 0], block::GREEN_STAINED_GLASS),
        ([1, 9, 0], block::GREEN_STAINED_GLASS),
        ([3, 8, 0], block::GLASS),
        ([3, 10, 0], block::GLASS),
    ] {
        world.set_block(p, id).unwrap();
    }
    let mut grid = Volume::default();
    grid.refresh(&world, Vec3::ZERO);
    let gpu = crate::gpu::GpuContext::headless(16, 16);
    let device = &gpu.device;
    let buffer = |size, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    use wgpu::BufferUsages as U;
    let glass = buffer(Volume::BYTES, U::STORAGE | U::COPY_DST);
    grid.upload(&gpu.queue, &glass);
    let bytes = 10 * 16;
    let output = buffer(bytes, U::STORAGE | U::COPY_SRC);
    let readback = buffer(bytes, U::MAP_READ | U::COPY_DST);
    let shader = concat!(
        include_str!("../../../shaders/lighting.wgsl"),
        include_str!("../../../shaders/transmission.wgsl"),
        r#"
@group(0) @binding(2) var<storage,read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1) fn probe() {
    let p = vec3<f32>(32.5, 40.0, 32.5);
    let up = vec3<f32>(0, 1, 0);
    let x = vec3<f32>(1, 0, 0);
    result[0] = vec4<f32>(glass_transmission(p - up, up), 1);
    result[1] = vec4<f32>(glass_transmission(p + 3.0*up, -up), 1);
    result[2] = vec4<f32>(glass_transmission(p + up*0.5, -up), 1);
    result[3] = vec4<f32>(glass_transmission(p + x, up), 1);
    result[4] = vec4<f32>(glass_transmission(p - x, up), 1);
    result[5] = vec4<f32>(glass_transmission(p - x*0.5, normalize(up+x)), 1);
    result[6] = vec4<f32>(glass_transmission(p + 2.0*up, up), 1);
    result[7] = vec4<f32>(glass_transmission(p + 3.0*x, up), 1);
    result[8] = vec4<f32>(glass_transmission(p + 3.0*x + up, up), 1);
    result[9] = vec4<f32>(glass_transmission(p + 2.0*x, up), 1);
}
"#
    )
    .replace("@group(3) @binding(3)", "@group(0) @binding(1)");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 1,
                resource: glass.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
    gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let actual = bytemuck::cast_slice::<u8, [f32; 4]>(&mapped);
    let [clear, r, g, b] = GlassTint::ALL.map(|t| Vec3::from_array(t.transmission()));
    let expected = [
        r * b,
        r * b,
        r.powf(0.5),
        g * g,
        Vec3::ONE,
        (r * g).powf(std::f32::consts::SQRT_2),
        Vec3::ONE,
        clear * clear,
        clear,
        Vec3::ONE,
    ];
    for (i, expected) in expected.into_iter().enumerate() {
        let value = Vec3::from_slice(&actual[i]);
        assert!(
            value.abs_diff_eq(expected, 1e-4),
            "ray {i}: {value:?} != {expected:?}"
        );
    }
}

#[test]
#[ignore = "requires a headless graphics adapter"]
fn stained_glass_filters_sunlight_on_the_ground_and_removal_restores_it() {
    use crate::{
        camera::Camera,
        render::{Renderer, RendererOptions},
        settings::{Air, Settings},
        texture::MaterialLibrary,
    };
    let mut gpu = crate::gpu::GpuContext::headless(160, 90);
    let settings = Settings {
        enhanced_lighting: true,
        atmosphere: Air::Clear,
        hiz: false,
        ..Default::default()
    };
    let materials = MaterialLibrary::load(
        &block::names().collect::<Vec<_>>(),
        std::path::Path::new("target/no-glass-test-assets"),
        None,
    )
    .unwrap();
    let mut renderer = Renderer::new(
        &gpu,
        materials,
        &settings,
        RendererOptions {
            greedy: true,
            post: false,
            terrain_seed: 42,
            show_clouds: false,
        },
    );
    renderer.enable_capture(&gpu, 160, 90);
    renderer.set_time(21600.);
    renderer.freeze_time(true);
    let camera = Camera::new(Vec3::new(32.5, 8., 36.5), 0., -0.5_f32.atan());
    let center = ChunkPos::new(2, 2);
    let mut world = flat();
    let refined = world.stream(
        center,
        64,
        128,
        1024,
        1024,
        Instant::now() + Duration::from_secs(10),
    );
    renderer.update(&gpu, &world, &refined, center, 64, 64, 128);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !renderer
        .clusters
        .values()
        .flatten()
        .any(|m| m.origin == [0; 3])
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        renderer.update(&gpu, &world, &[], center, 64, 64, 128);
    }
    // Keep the receiver mesh fixed. The glass is above the camera, outside its view.
    let mut sample = |id| {
        world.set_block([32, 10, 32], id).unwrap();
        renderer.update_environment(&world, camera.position);
        renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
        let (_, _, pixels) = renderer.read_capture(&gpu).unwrap();
        let i = (45 * 160 + 80) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let air = sample(block::AIR);
    let clear = sample(block::GLASS);
    assert!(
        (0..3).all(|i| clear[i] < air[i]),
        "air={air:?} clear={clear:?}"
    );
    let red = sample(block::RED_STAINED_GLASS);
    let blue = sample(block::BLUE_STAINED_GLASS);
    assert!(
        red[0] > blue[0] && red[2] < blue[2] && red[1] < clear[1],
        "clear={clear:?} red={red:?} blue={blue:?}"
    );
    assert_eq!(sample(block::AIR), air);
}
