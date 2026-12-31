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
        return reference_stages(gpu, opts.size, hdr, &sampler);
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
    hdr: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> Result<Vec<(Draw, wgpu::TextureView)>, String> {
    let source = [
        lighting_core::reference::DISPLAY,
        include_str!("../shaders/reference_post.wgsl"),
    ]
    .concat();
    let module = render::shader(gpu, &source)?;
    let mut passes = Vec::new();
    let sizes = lighting_core::reference::bloom_sizes(size);
    let mut previous = hdr.clone();
    for level in sizes {
        let draw = Draw::new(
            gpu,
            &module,
            Stage::Down,
            &[TextureView(&previous), Sampler(sampler)],
        )?;
        previous = render::target(gpu, level, 1, HDR);
        passes.push((draw, previous.clone()));
    }
    // Accumulate each coarser result into its matching finer level, using a
    // distinct target because wgpu cannot sample an attachment while writing it.
    for level in [1, 0] {
        let draw = Draw::new(
            gpu,
            &module,
            Stage::Up,
            &[
                TextureView(&previous),
                Sampler(sampler),
                TextureView(&passes[level].1),
            ],
        )?;
        previous = render::target(gpu, sizes[level], 1, HDR);
        passes.push((draw, previous.clone()));
    }
    let composite = Draw::new(
        gpu,
        &module,
        Stage::Composite,
        &[TextureView(hdr), Sampler(sampler), TextureView(&previous)],
    )?;
    passes.push((composite, render::target(gpu, size, 1, OUTPUT)));
    Ok(passes)
}
