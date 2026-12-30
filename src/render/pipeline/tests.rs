use super::{GpuContext, chunk_shader, scene_shader};
use crate::render::uniforms::Globals;
use bytemuck::Zeroable;
use wgpu::util::DeviceExt;

// Exercise the production WGSL directly, without a world, a camera or a local material pack.
fn probe(
    gpu: &GpuContext,
    source: &str,
    body: &str,
    inputs: &[wgpu::BindingResource<'_>],
    count: u32,
) -> Vec<[f32; 4]> {
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("lighting-probe"),
        source: scene_shader(&format!(
            "{source}\n@group(0) @binding(5) var<storage, read_write> results: array<vec4<f32>>;
             @compute @workgroup_size(1) fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
                 {body}
             }}"
        )),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(count) * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let mut entries: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    entries.push(wgpu::BindGroupEntry {
        binding: 5,
        resource: output.as_entire_binding(),
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(count, 1, 1);
    }
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    wgpu::util::DownloadBuffer::read_buffer(device, &gpu.queue, &output.slice(..), move |data| {
        tx.send(data.unwrap()).unwrap();
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    bytemuck::cast_slice(&rx.recv().unwrap()).to_vec()
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn sun_specular_rejects_backlit_geometry_and_backfacing_detail() {
    let gpu = GpuContext::headless(1, 1);
    let globals = Globals {
        sun: [0.6, 0.8, 0., 0.],
        sun_light: [1.; 4],
        ..Globals::zeroed()
    };
    let buffer = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&globals),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let values = probe(
        &gpu,
        &chunk_shader(),
        r#"
        let up = vec3<f32>(0, 1, 0);
        let side = vec3<f32>(1, 0, 0);
        let view = vec3<f32>(-0.6, 0.8, 0);
        let f0 = vec3<f32>(0.04);
        results[0] = vec4<f32>(
            specular_sun(up, up, view, 0.5, f0).r,
            specular_sun(-side, up, view, 0.5, f0).r,
            specular_sun(up, side, view, 0.5, f0).r,
            specular_sun(up, -side, view, 0.5, f0).r
        );"#,
        &[buffer.as_entire_binding()],
        1,
    );
    let [lit, backlit, backfacing, unlit] = values[0];
    assert!(lit > 0.0 && lit.is_finite());
    assert_eq!([backlit, backfacing, unlit], [0.; 3]);
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn bloom_weights_all_sixteen_pixel_positions_equally() {
    let gpu = GpuContext::headless(64, 4);
    // One red impulse per 4x4 footprint; green and blue check constant input.
    let mut pixels = [[0u8, 255, 0, 255]; 64 * 4];
    for i in 0..16 {
        pixels[(i / 4) * 64 + i * 4 + i % 4][0] = 255;
    }
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&pixels),
    );
    let view = texture.create_view(&Default::default());
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let values = probe(
        &gpu,
        &crate::render::post::post_shader_source(),
        r#"
        let size = vec2<f32>(16, 1);
        let uv = (vec2<f32>(id.xy) + 0.5) / size;
        results[id.x] = vec4<f32>(bloom_source(uv, size), 1.0);"#,
        &[
            wgpu::BindingResource::TextureView(&view),
            wgpu::BindingResource::Sampler(&sampler),
        ],
        16,
    );
    for (i, [r, g, b, _]) in values.into_iter().enumerate() {
        assert!((r - 1. / 16.).abs() < 0.001, "position {i}: {r}");
        assert_eq!([g, b], [1., 0.]);
    }
}
