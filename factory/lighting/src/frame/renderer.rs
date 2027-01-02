use glam::{Mat4, Vec3, camera::rh};
use lighting_core::{daylight, shadow};
use terrain::units::MAX_WORLD_HEIGHT;
use wgpu::{BindingResource, BufferUsages as Usage, TextureView};

use super::super::{gpu::Gpu, shader};
use super::metrics::Counters;
use super::options::{LocalMode, Options};
use super::path::{PathCounters, TileMap};
use super::render::{self, Draw, Stage, Timer};
use super::{Fixture, Inputs, Mesh, post};

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(super) struct Globals {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub light_view_proj: [[[f32; 4]; 4]; shadow::CASCADES],
    camera_anchor: [i32; 4],
    pub eye: [f32; 4],
    pub sun: [f32; 4],
    sun_light: [f32; 4],
    sky_light: [f32; 4],
    sky_phase: [f32; 4],
    pub sky_params: [f32; 4],
    horizon_color: [f32; 4],
    zenith_color: [f32; 4],
    shadow_splits: [f32; 4],
    shadow_depth: [f32; 4],
    shadow_texel: [f32; 4],
    material_flags: [u32; 4],
}

impl Globals {
    fn new(opts: &Options, f: &Fixture, has_glass: bool) -> Self {
        let anchor = f.eye.floor();
        let eye = f.eye - anchor;
        let dir = (f.target - f.eye).normalize();
        let aspect = opts.size[0] as f32 / opts.size[1] as f32;
        let zfar = if opts.scene == "ridge" { 512. } else { 256. };
        let view_proj = rh::proj::directx::perspective(70f32.to_radians(), aspect, 0.05, zfar)
            * rh::view::look_to_mat4(eye, dir, Vec3::Y);
        let mut globals = Self::for_camera(f.eye, view_proj, opts.time, opts.shadows);
        globals.material_flags = [
            opts.channel as u32,
            u32::from(opts.local != LocalMode::Off),
            u32::from(opts.shadows),
            u32::from(globals.sun_light[3] > 0. && opts.sun_filter && has_glass),
        ];
        globals
    }

    pub(super) fn for_camera(position: Vec3, view_proj: Mat4, time: f32, shadows: bool) -> Self {
        let anchor = position.floor();
        let eye = position - anchor;
        let sun = shadow::sun_direction(time);
        let projection = shadow::Projection::new(sun, MAX_WORLD_HEIGHT);
        let sky = daylight::sample(sun.y.clamp(-1., 1.).asin().to_degrees());
        let lit = sun.y > 0. && sky.sun_intensity > 0.;
        let rgba = |rgb: [f32; 3], a| Vec3::from_array(rgb).extend(a).to_array();
        Self {
            view_proj: view_proj.to_cols_array_2d(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            light_view_proj: shadow::RADII.map(|r| {
                projection
                    .cascade(position, r)
                    .matrix(anchor)
                    .to_cols_array_2d()
            }),
            camera_anchor: anchor.as_ivec3().extend(0).to_array(),
            eye: eye.extend(0.).to_array(),
            sun: sun.extend(u32::from(lit && shadows) as f32).to_array(),
            sun_light: rgba(sky.sun, if lit { sky.sun_intensity } else { 0. }),
            sky_light: rgba(sky.ambient, sky.ambient_scale),
            sky_phase: [sky.night, sky.twilight, 0., 0.],
            sky_params: [
                time.rem_euclid(nature_core::DAY_CYCLE_SECONDS) / nature_core::DAY_CYCLE_SECONDS,
                0.,
                0.,
                sky.daylight,
            ],
            horizon_color: rgba(sky.horizon, 0.),
            zenith_color: rgba(sky.zenith, 0.),
            shadow_splits: shadow::RADII,
            shadow_depth: projection.depth_ranges(),
            shadow_texel: shadow::world_texels(),
            material_flags: [0; 4],
        }
    }
}

pub(super) fn shadow_map(
    gpu: &Gpu,
    enabled: bool,
) -> (TextureView, wgpu::Sampler, Vec<TextureView>) {
    let size = if enabled { shadow::SIZE } else { 1 };
    let map = render::target(gpu, [size; 2], shadow::CASCADES as u32, render::DEPTH);
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        compare: Some(wgpu::CompareFunction::LessEqual),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    if !enabled {
        return (map, sampler, Vec::new());
    }
    let layers = (0..shadow::CASCADES as u32)
        .map(|layer| {
            map.texture().create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (map, sampler, layers)
}

pub(super) struct Renderer {
    vertices: wgpu::Buffer,
    opaque_end: u32,
    end: u32,
    shadows: Option<(Draw, Vec<TextureView>)>,
    depth: TextureView,
    colors: Vec<TextureView>,
    opaque: Draw,
    sky: Option<Draw>,
    glass: Option<Draw>,
    post: Vec<(Draw, TextureView)>,
}

#[derive(Clone, Copy)]
pub(super) enum Output<'a> {
    Color,
    Work,
    Path(&'a TileMap),
}

impl Renderer {
    // The pack's static-shadow path only binds vertex light levels and the
    // frame uniform. There are no per-lamp buffers or solar depth passes.
    pub fn lightmap(
        gpu: &Gpu,
        fixture: &Fixture,
        mesh: &Mesh,
        opts: &Options,
    ) -> Result<Self, String> {
        let module = render::shader(gpu, &shader::lightmap())?;
        let globals = Globals::new(opts, fixture, false);
        let params = render::buffer(gpu, &[globals], Usage::UNIFORM);
        let draw = |stage| Draw::new(gpu, &module, stage, &[params.as_entire_binding()]);
        let end = mesh.vertices.len() as u32;
        let depth = render::target(gpu, opts.size, 1, render::DEPTH);
        let hdr = render::target(gpu, opts.size, 1, render::HDR);
        let post = post::stages(gpu, opts, &globals, &hdr, &depth)?;
        Ok(Self {
            vertices: render::buffer(gpu, &mesh.vertices, Usage::VERTEX),
            opaque_end: mesh.opaque,
            end,
            shadows: None,
            depth,
            colors: vec![hdr],
            opaque: draw(Stage::Opaque)?,
            sky: (opts.channel == 0).then(|| draw(Stage::Sky)).transpose()?,
            glass: (end > mesh.opaque)
                .then(|| draw(Stage::Glass))
                .transpose()?,
            post,
        })
    }

    pub fn new(
        gpu: &Gpu,
        inputs: &Inputs,
        opts: &Options,
        output: Output<'_>,
    ) -> Result<Self, String> {
        let (probe, stage, target_count) = match (output, &inputs.volumes.summary) {
            (Output::Color, None) => (shader::Probe::None, Stage::Opaque, 1),
            (Output::Work, None) => (shader::Probe::Work, Stage::Work, render::COUNTER_TARGETS),
            (Output::Work, Some(_)) => (shader::Probe::Audit, Stage::Audit, render::AUDIT_TARGETS),
            (Output::Path(_), None) => (shader::Probe::Path, Stage::Path, render::PATH_TARGETS),
            (_, Some(_)) => return Err("预判摘要只能用于独立核对帧".into()),
        };
        let wgsl = if matches!(output, Output::Color) && opts.look == super::options::Look::Mellow {
            shader::mellow_frame(
                opts.local_layout,
                opts.sun_layout,
                opts.word_cache,
                opts.visibility_cache,
            )
        } else {
            shader::frame(
                opts.local_layout,
                opts.sun_layout,
                opts.word_cache,
                probe,
                opts.visibility_cache,
            )
        };
        let module = render::shader(gpu, &wgsl)?;
        let globals = Globals::new(opts, &inputs.fixture, inputs.volumes.glass > 0);
        let params = render::buffer(gpu, &[globals], Usage::UNIFORM);
        let vertices = render::buffer(gpu, &inputs.mesh.vertices, Usage::VERTEX);
        let local = render::buffer(gpu, &inputs.volumes.local, Usage::STORAGE);
        let sun = render::buffer(gpu, &inputs.volumes.sun, Usage::STORAGE);
        let (map, sampler, layers) = shadow_map(gpu, globals.sun[3] > 0.);
        let shadows = if !layers.is_empty() {
            let draw = Draw::new(gpu, &module, Stage::Shadow, &[params.as_entire_binding()])?;
            Some((draw, layers))
        } else {
            None
        };
        let mut bindings = vec![
            params.as_entire_binding(),
            BindingResource::TextureView(&map),
            BindingResource::Sampler(&sampler),
            sun.as_entire_binding(),
            local.as_entire_binding(),
        ];
        let occupancy = match output {
            Output::Path(map) => Some(render::buffer(gpu, &map.bits, Usage::STORAGE)),
            _ if opts.visibility_cache => Some(render::buffer(
                gpu,
                &inputs.volumes.visibility,
                Usage::STORAGE,
            )),
            _ => inputs
                .volumes
                .summary
                .as_ref()
                .map(|summary| render::buffer(gpu, &summary.tiles, Usage::STORAGE)),
        };
        if let Some(buffer) = &occupancy {
            bindings.push(buffer.as_entire_binding());
        }
        let depth = render::target(gpu, opts.size, 1, render::DEPTH);
        let end = inputs.mesh.vertices.len() as u32;
        let opaque_end = inputs.mesh.opaque;
        // Specialize only surface fragments. All modes see the same lamps and voxel masks.
        let constants: &[(&str, f64)] = match (output, opts.local) {
            (Output::Path(map), LocalMode::Full) => &[("PATH_EDGE", map.edge as f64)],
            (Output::Path(_), _) => return Err("路径统计需要完整局部光".into()),
            (_, LocalMode::OpaqueOnly) => &[("LOCAL_GLASS_FILTER", 0.)],
            (_, LocalMode::Unoccluded) => &[("LOCAL_OCCLUSION", 0.)],
            (_, LocalMode::Full | LocalMode::Off) => &[],
        };
        let surface = |stage| Draw::with_constants(gpu, &module, stage, &bindings, constants);
        let opaque = surface(stage)?;
        let (colors, sky, glass, post) = if !matches!(output, Output::Color) {
            let targets = (0..target_count)
                .map(|_| render::target(gpu, opts.size, 1, render::METRICS))
                .collect();
            (targets, None, None, Vec::new())
        } else {
            let hdr = render::target(gpu, opts.size, 1, render::HDR);
            let sky = (opts.channel == 0)
                .then(|| Draw::new(gpu, &module, Stage::Sky, &bindings[..1]))
                .transpose()?;
            let glass = (end > opaque_end)
                .then(|| surface(Stage::Glass))
                .transpose()?;
            let post = post::stages(gpu, opts, &globals, &hdr, &depth)?;
            (vec![hdr], sky, glass, post)
        };
        Ok(Self {
            vertices,
            opaque_end,
            end,
            shadows,
            depth,
            colors,
            opaque,
            sky,
            glass,
            post,
        })
    }

    pub fn pass_counts(&self, refresh: bool) -> (usize, usize) {
        let shadows = if refresh && self.shadows.is_some() {
            shadow::CASCADES
        } else {
            0
        };
        (shadows, self.post.len())
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        refresh: bool,
        timer: &mut Option<Timer<'_>>,
    ) {
        if refresh && let Some((draw, layers)) = &self.shadows {
            for (layer, view) in layers.iter().enumerate() {
                let mut pass = render::pass(encoder, "shadow", &[], Some(view), timer);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                draw.run(&mut pass, 0..self.opaque_end, layer as u32);
            }
        }
        {
            let mut pass = render::pass(encoder, "scene", &self.colors, Some(&self.depth), timer);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            self.opaque.run(&mut pass, 0..self.opaque_end, 0);
            if let Some(sky) = &self.sky {
                sky.run(&mut pass, 0..3, 0);
            }
            if let Some(glass) = &self.glass {
                glass.run(&mut pass, self.opaque_end..self.end, 0);
            }
        }
        for (draw, target) in &self.post {
            let mut pass = render::pass(encoder, "post", std::slice::from_ref(target), None, timer);
            draw.run(&mut pass, 0..3, 0);
        }
    }

    pub fn submit(&self, gpu: &Gpu) {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.encode(&mut encoder, true, &mut None);
        gpu.queue.submit([encoder.finish()]);
    }

    pub fn pixels(&self, gpu: &Gpu) -> Result<Vec<u8>, String> {
        let (_, output) = self.post.last().ok_or("诊断帧没有彩色输出")?;
        let pixels = render::read::<[u8; 4]>(gpu, output)?;
        Ok(pixels.into_flattened())
    }

    pub fn path_counters(&self, gpu: &Gpu) -> Result<PathCounters, String> {
        let [lengths, short, medium, long] = self.colors.as_slice() else {
            return Err("路径统计帧缺少计数附件".into());
        };
        Ok(PathCounters {
            lengths: render::read(gpu, lengths)?,
            bands: [
                render::read(gpu, short)?,
                render::read(gpu, medium)?,
                render::read(gpu, long)?,
            ],
        })
    }

    pub fn counters(&self, gpu: &Gpu) -> Result<Counters, String> {
        let [local, other, lengths, extra @ ..] = self.colors.as_slice() else {
            return Err("计时帧没有诊断附件".into());
        };
        Ok(Counters {
            local: render::read(gpu, local)?,
            other: render::read(gpu, other)?,
            lengths: render::read(gpu, lengths)?,
            audit: extra
                .first()
                .map(|view| render::read(gpu, view))
                .transpose()?,
        })
    }
}
