//! Check the shader port independently of rasterization, then check its two switches.
use super::options::Look;
use super::{Gpu, Options, picture, render, words};
use lighting_core::reference::{DISPLAY, SURFACE};

// Captured from the Mellow 3.5.1 GLSL functions with the inputs in reference_probe.wgsl.
// Per pair: linear RGB after terrain lighting, static visibility, then display RGB
// for a separate HDR / bloom pair and the block light attenuation.
const EXPECTED: [[f32; 4]; 6] = [
    [0.27323028, 0.10072183, 0.04814899, 0.48867747],
    [0.5513646, 0.97982067, 1., 0.03173468],
    [0.35896033, 0.09252261, 0.03142854, 1.],
    [0.50913656, 0.9955139, 1., 0.19326432],
    [0.30939069, 0.0759254, 0.02506151, 1.],
    [0.35328349, 0.99969119, 1., 0.6533702],
];

fn check_samples(gpu: &Gpu) -> Result<(), String> {
    let source = [
        SURFACE,
        DISPLAY,
        include_str!("../shaders/reference_probe.wgsl"),
    ]
    .concat();
    let module = render::shader(gpu, &source)?;
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("reference lighting samples"),
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
    let output = gpu.buffer(size_of_val(&EXPECTED), wgpu::BufferUsages::STORAGE);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output.as_entire_binding(),
        }],
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(3, 1, 1);
    }
    gpu.queue.submit([encoder.finish()]);
    let actual = gpu.read::<[f32; 4]>(&output)?;
    for (row, (sample, expected)) in actual.iter().zip(EXPECTED).enumerate() {
        if sample
            .iter()
            .zip(expected)
            .any(|(&a, b)| !a.is_finite() || (a - b).abs() > 1e-4)
        {
            return Err(format!(
                "光影移植数值偏差过大，样本 {row}，原包 {expected:?}，实际 {sample:?}"
            ));
        }
    }
    println!("frame reference | 3 GLSL terrain and display samples OK");
    Ok(())
}

pub(super) fn check(gpu: &Gpu) -> Result<(), String> {
    check_samples(gpu)?;
    let mut opts = Options::preset("atrium");
    opts.size = [161, 90];
    let mut results = Vec::new();
    for (base, graded) in [
        (Look::Native, Look::Display),
        (Look::Lightmap, Look::Reference),
    ] {
        opts.post = false;
        opts.look = base;
        let raw = picture(gpu, &opts)?;
        opts.look = graded;
        words::compare_pixels(&opts, &raw, &picture(gpu, &opts)?)?;

        opts.post = true;
        for look in [base, graded] {
            opts.look = look;
            let image = picture(gpu, &opts)?;
            if image == raw || results.contains(&image) {
                return Err(format!(
                    "光影切换未产生独立画面，检查 lighting capture {}",
                    opts.replay()
                ));
            }
            if look == Look::Reference {
                words::compare_pixels(&opts, &image, &picture(gpu, &opts)?)?;
            }
            results.push(image);
        }
    }
    println!(
        "frame atrium | 4 looks distinct, post bypass identical by lighting, reference repeat identical (RGBA8)"
    );
    Ok(())
}
