use lighting_core::post::{self, PostParams};
use wgpu::{
    BindingResource::{Sampler, TextureView},
    BufferUsages,
};

use super::super::gpu::Gpu;
use super::options::Options;
use super::render::{self, Draw, HDR, OUTPUT, Stage};
use super::renderer::Globals;

pub(super) fn stages(
    gpu: &Gpu,
    opts: &Options,
    globals: &Globals,
    hdr: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> Result<Vec<(Draw, wgpu::TextureView)>, String> {
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let direct = !opts.post || opts.channel != 0;
    if !direct && opts.look.display() {
        return reference_stages(gpu, opts.size, globals, hdr, depth, &sampler);
    }
    let module = render::shader(
        gpu,
        &[include_str!("../shaders/post.wgsl"), post::WGSL].concat(),
    )?;
    let small = post::bloom_size(opts.size);
    let params = PostParams::new(
        opts.size,
        globals.sky_params[3],
        direct,
        globals.inv_view_proj,
    );
    let uniform = render::buffer(gpu, &[params], BufferUsages::UNIFORM);
    let bloom = render::target(gpu, small, 1, HDR);
    let mut passes = Vec::new();
    if !direct {
        let bright = Draw::new(
            gpu,
            &module,
            Stage::Bright,
            &[
                TextureView(hdr),
                Sampler(&sampler),
                uniform.as_entire_binding(),
            ],
        )?;
        passes.push((bright, bloom.clone()));
        let blur = render::shader(gpu, post::BLUR)?;
        let tmp = render::target(gpu, small, 1, HDR);
        let [horizontal, vertical] = post::blur_steps(small);
        for (source, target, step) in [(&bloom, &tmp, horizontal), (&tmp, &bloom, vertical)] {
            let direction = render::buffer(gpu, &step, BufferUsages::UNIFORM);
            let draw = Draw::new(
                gpu,
                &blur,
                Stage::Blur,
                &[
                    TextureView(source),
                    Sampler(&sampler),
                    direction.as_entire_binding(),
                ],
            )?;
            passes.push((draw, target.clone()));
        }
    }
    let composite = Draw::new(
        gpu,
        &module,
        Stage::Composite,
        &[
            TextureView(hdr),
            Sampler(&sampler),
            uniform.as_entire_binding(),
            TextureView(&bloom),
            TextureView(depth),
        ],
    )?;
    passes.push((composite, render::target(gpu, opts.size, 1, OUTPUT)));
    Ok(passes)
}

fn reference_stages(
    gpu: &Gpu,
    size: [u32; 2],
    globals: &Globals,
    hdr: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> Result<Vec<(Draw, wgpu::TextureView)>, String> {
    use glam::{Mat4, Vec3};
    let source = mellow_core::display_shader(OUTPUT.is_srgb(), 1);
    let module = render::shader(gpu, &source)?;
    let params = mellow_core::DisplayParams::new(
        size,
        Mat4::from_cols_array_2d(&globals.view_proj),
        Vec3::from_slice(&globals.eye[..3]),
        Vec3::from_slice(&globals.sun[..3]),
        0.0,
        0.0,
    );
    let uniform = render::buffer(gpu, &[params], BufferUsages::UNIFORM);
    let shaft_extent = mellow_core::shaft_size(size);
    let shaft_raw = render::target(gpu, shaft_extent, 1, HDR);
    let shaft_smooth = render::target(gpu, shaft_extent, 1, HDR);
    let mut passes: Vec<(Draw, wgpu::TextureView)> = Vec::new();
    passes.push((
        Draw::with_bindings(
            gpu,
            &module,
            Stage::Shafts,
            &[
                (0, TextureView(hdr)),
                (1, Sampler(sampler)),
                (3, TextureView(depth)),
                (4, uniform.as_entire_binding()),
            ],
            &[],
        )?,
        shaft_raw.clone(),
    ));
    passes.push((
        Draw::new(
            gpu,
            &module,
            Stage::ShaftBlur,
            &[TextureView(&shaft_raw), Sampler(sampler)],
        )?,
        shaft_smooth.clone(),
    ));

    let mut bloom_targets: Vec<wgpu::TextureView> = Vec::new();
    let mut previous = hdr.clone();
    for (index, step) in mellow_core::bloom_steps(size).into_iter().enumerate() {
        let draw = if let Some(level) = step.detail {
            Draw::new(
                gpu,
                &module,
                Stage::Up,
                &[
                    TextureView(&previous),
                    Sampler(sampler),
                    TextureView(&bloom_targets[level]),
                ],
            )?
        } else if index == 0 {
            Draw::new(
                gpu,
                &module,
                Stage::DownFirst,
                &[
                    TextureView(&previous),
                    Sampler(sampler),
                    TextureView(&shaft_smooth),
                ],
            )?
        } else {
            Draw::new(
                gpu,
                &module,
                Stage::Down,
                &[TextureView(&previous), Sampler(sampler)],
            )?
        };
        previous = render::target(gpu, step.size, 1, HDR);
        bloom_targets.push(previous.clone());
        passes.push((draw, previous.clone()));
    }
    let composite = Draw::with_bindings(
        gpu,
        &module,
        Stage::Composite,
        &[
            (0, TextureView(hdr)),
            (1, Sampler(sampler)),
            (2, TextureView(&previous)),
            (4, uniform.as_entire_binding()),
            (5, TextureView(&shaft_smooth)),
        ],
        &[],
    )?;
    passes.push((composite, render::target(gpu, size, 1, OUTPUT)));
    Ok(passes)
}
