//! Check the shader port independently of rasterization, then check its two switches.
use super::options::Look;
use super::{Gpu, Options, picture, render, words};
use mellow_core::{DISPLAY, SURFACE};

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
    check_low_sun_ridge(gpu)?;
    Ok(())
}

fn check_low_sun_ridge(gpu: &Gpu) -> Result<(), String> {
    let mut opts = Options::preset("ridge");
    opts.size = [160, 90];
    opts.look = Look::Mellow;
    let mellow = picture(gpu, &opts)?;
    if mellow != picture(gpu, &opts)? {
        return Err("mellow 低太阳山脊重复出图不一致".into());
    }
    opts.look = Look::Display;
    let legacy_display = picture(gpu, &opts)?;
    if mellow == legacy_display {
        return Err("mellow 未在低太阳山脊场景应用独立受光与山脊光束".into());
    }

    // Measure average red/blue ratio on the lower mountain silhouette rows vs upper sky rows.
    let [w, h] = [opts.size[0] as usize, opts.size[1] as usize];
    let mut sky_luma = 0.0_f64;
    let mut sky_count = 0usize;
    let mut ridge_red = 0.0_f64;
    let mut ridge_blue = 0.0_f64;
    let mut ridge_luma = 0.0_f64;
    let mut ridge_count = 0usize;
    for y in 8..24 {
        for x in w / 4..w * 3 / 4 {
            let p = &mellow[(y * w + x) * 4..(y * w + x) * 4 + 3];
            sky_luma += 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
            sky_count += 1;
        }
    }
    for y in h * 68 / 100..h * 86 / 100 {
        for x in w / 5..w * 4 / 5 {
            let p = &mellow[(y * w + x) * 4..(y * w + x) * 4 + 3];
            ridge_red += p[0] as f64;
            ridge_blue += p[2] as f64;
            ridge_luma += 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
            ridge_count += 1;
        }
    }
    let sky_mean = sky_luma / sky_count as f64;
    let ridge_mean = ridge_luma / ridge_count as f64;
    if !(sky_mean > ridge_mean * 2.2 && ridge_blue > ridge_red) {
        return Err(format!(
            "mellow 低太阳挡日山体未保持冷暗剪影：sky_luma={sky_mean:.1} ridge_luma={ridge_mean:.1} ridge_r={:.1} ridge_b={:.1}",
            ridge_red / ridge_count as f64,
            ridge_blue / ridge_count as f64
        ));
    }
    println!(
        "frame ridge | mellow low-sun silhouette cool & dark (sky={sky_mean:.1}, ridge={ridge_mean:.1}, B>R) OK"
    );
    Ok(())
}
