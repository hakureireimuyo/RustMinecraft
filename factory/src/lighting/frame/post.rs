use wgpu::{
    BindingResource::{Sampler, TextureView},
    BufferUsages,
};

use super::super::{core, gpu::Gpu};
use super::options::Options;
use super::render::{self, Draw, HDR, OUTPUT, Stage};
use super::renderer::Globals;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    inv_view_proj: [[f32; 4]; 4],
}

pub(super) fn stages(
    gpu: &Gpu,
    opts: &Options,
    globals: &Globals,
    hdr: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> Result<Vec<(Draw, wgpu::TextureView)>, String> {
    let module = render::shader(
        gpu,
        &[include_str!("../shaders/post.wgsl"), core::POST].concat(),
    )?;
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let direct = !opts.post || opts.channel != 0;
    let small = opts.size.map(|v| v.div_ceil(4));
    let [w, h] = small.map(|v| v as f32);
    let day = globals.sky_params[3];
    let params = Params {
        a: [1.08 + 0.54 * (1. - day), 0.14, 1.02, 1.],
        b: [0.075, 1.1, opts.size[0] as f32, opts.size[1] as f32],
        c: [u32::from(direct) as f32, day, w, h],
        d: [2.8, 2.5, 0., 0.],
        inv_view_proj: globals.inv_view_proj,
    };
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
        let blur = render::shader(gpu, core::BLUR)?;
        let tmp = render::target(gpu, small, 1, HDR);
        for (source, target, step) in [
            (&bloom, &tmp, [1. / w, 0., 0., 0.]),
            (&tmp, &bloom, [0., 1. / h, 0., 0.]),
        ] {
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
