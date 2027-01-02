//! Render resources local to this workstation. The game has a separate GPU host.

use wgpu::{BindingResource, TextureFormat as Format, util::DeviceExt};

use super::super::gpu::Gpu;
use super::mesh::Vertex;

pub(super) const HDR: Format = Format::Rgba16Float;
pub(super) const DEPTH: Format = Format::Depth32Float;
pub(super) const OUTPUT: Format = Format::Rgba8UnormSrgb;
pub(super) const VISIBILITY: Format = Format::R32Float;
pub(super) const METRICS: Format = Format::Rgba16Uint;
pub(super) const COUNTER_TARGETS: usize = 3;
pub(super) const AUDIT_TARGETS: usize = COUNTER_TARGETS + 1;
pub(super) const PATH_TARGETS: usize = 4;

pub(super) fn buffer<T: bytemuck::Pod>(
    gpu: &Gpu,
    data: &[T],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    gpu.device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(data),
            usage,
        })
}

pub(super) fn target(
    gpu: &Gpu,
    [width, height]: [u32; 2],
    layers: u32,
    format: Format,
) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
        | if matches!(format, OUTPUT | METRICS | VISIBILITY) {
            wgpu::TextureUsages::COPY_SRC
        } else {
            wgpu::TextureUsages::TEXTURE_BINDING
        };
    gpu.device
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

pub(super) fn read<T: bytemuck::Pod>(
    gpu: &Gpu,
    view: &wgpu::TextureView,
) -> Result<Vec<T>, String> {
    let texture = view.texture();
    let size = texture.size();
    let bytes = size.width * size_of::<T>() as u32;
    let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let stride = bytes.div_ceil(alignment) * alignment;
    let copy = gpu.buffer(
        (stride * size.height) as usize,
        wgpu::BufferUsages::COPY_DST,
    );
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &copy,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    gpu.queue.submit([encoder.finish()]);
    let mut data = gpu.read::<T>(&copy)?;
    let width = size.width as usize;
    let pitch = stride as usize / size_of::<T>();
    if pitch != width {
        for y in 1..size.height as usize {
            data.copy_within(y * pitch..y * pitch + width, y * width);
        }
        data.truncate(width * size.height as usize);
    }
    Ok(data)
}

pub(super) fn shader(gpu: &Gpu, source: &str) -> Result<wgpu::ShaderModule, String> {
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lighting-frame"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    match pollster::block_on(scope.pop()) {
        Some(error) => Err(format!("工位帧着色器校验失败：{error}")),
        None => Ok(module),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Stage {
    Shadow,
    TerrainShadow,
    Receiver,
    Opaque,
    Glass,
    Sky,
    Work,
    Audit,
    Path,
    Bright,
    Blur,
    Shafts,
    ShaftBlur,
    DownFirst,
    Down,
    Up,
    Composite,
}

pub(super) struct Draw {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

impl Draw {
    pub fn new(
        gpu: &Gpu,
        module: &wgpu::ShaderModule,
        stage: Stage,
        resources: &[BindingResource<'_>],
    ) -> Result<Self, String> {
        Self::with_constants(gpu, module, stage, resources, &[])
    }

    pub fn with_constants(
        gpu: &Gpu,
        module: &wgpu::ShaderModule,
        stage: Stage,
        resources: &[BindingResource<'_>],
        constants: &[(&str, f64)],
    ) -> Result<Self, String> {
        let bindings: Vec<_> = resources
            .iter()
            .enumerate()
            .map(|(i, resource)| (i as u32, resource.clone()))
            .collect();
        Self::with_bindings(gpu, module, stage, &bindings, constants)
    }

    pub fn with_bindings(
        gpu: &Gpu,
        module: &wgpu::ShaderModule,
        stage: Stage,
        bindings: &[(u32, BindingResource<'_>)],
        constants: &[(&str, f64)],
    ) -> Result<Self, String> {
        use Stage::*;
        let (vs, fs, formats): (_, _, &[Format]) = match stage {
            Shadow | TerrainShadow => ("vs_shadow", None, &[]),
            Receiver => ("vs_receiver", Some("fs_receiver"), &[VISIBILITY]),
            Sky => ("vs_sky", Some("fs_sky"), &[HDR]),
            Opaque | Glass => ("vs_surface", Some("fs_surface"), &[HDR]),
            Work => ("vs_surface", Some("fs_work"), &[METRICS; COUNTER_TARGETS]),
            Audit => ("vs_surface", Some("fs_audit"), &[METRICS; AUDIT_TARGETS]),
            Path => ("vs_surface", Some("fs_path"), &[METRICS; PATH_TARGETS]),
            Bright => ("vs_post", Some("fs_bright"), &[HDR]),
            Blur => ("vs_post", Some("fs_blur"), &[HDR]),
            Shafts => ("vs_post", Some("fs_shafts"), &[HDR]),
            ShaftBlur => ("vs_post", Some("fs_shaft_blur"), &[HDR]),
            DownFirst => ("vs_post", Some("fs_down_first"), &[HDR]),
            Down => ("vs_post", Some("fs_down"), &[HDR]),
            Up => ("vs_post", Some("fs_up"), &[HDR]),
            Composite => ("vs_post", Some("fs_composite"), &[OUTPUT]),
        };
        let mesh = matches!(
            stage,
            Shadow | TerrainShadow | Opaque | Glass | Work | Audit | Path
        );
        let positions = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<[f32; 3]>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        })];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x4],
        })];
        let targets: Vec<_> = formats
            .iter()
            .map(|&format| {
                Some(wgpu::ColorTargetState {
                    format,
                    blend: (stage == Glass).then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })
            })
            .collect();
        let label = fs.unwrap_or(vs);
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: match stage {
                        TerrainShadow => &positions,
                        _ if mesh => &buffers,
                        _ => &[],
                    },
                },
                fragment: fs.map(|name| wgpu::FragmentState {
                    module,
                    entry_point: Some(name),
                    targets: &targets,
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: mesh.then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: (mesh || stage == Sky).then_some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!matches!(stage, Glass | Sky)),
                    depth_compare: Some(if stage == Sky {
                        wgpu::CompareFunction::Equal
                    } else {
                        wgpu::CompareFunction::Less
                    }),
                    stencil: Default::default(),
                    // Match the game's sun-shadow-pipeline on the mountain probe.
                    bias: if stage == TerrainShadow {
                        wgpu::DepthBiasState {
                            constant: 2,
                            slope_scale: 1.5,
                            clamp: 0.0,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(format!("{label} 管线校验失败：{error}"));
        }
        let entries = bindings
            .iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: resource.clone(),
            })
            .collect::<Vec<_>>();
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(format!("{label} 资源绑定失败：{error}"));
        }
        Ok(Self { pipeline, group })
    }

    pub fn run(&self, pass: &mut wgpu::RenderPass<'_>, vertices: std::ops::Range<u32>, layer: u32) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(vertices, layer..layer + 1);
    }
}

pub(super) struct Timer<'a> {
    pub queries: &'a wgpu::QuerySet,
    pub next: u32,
}

pub(super) fn pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    colors: &[wgpu::TextureView],
    depth: Option<&wgpu::TextureView>,
    timer: &mut Option<Timer<'_>>,
) -> wgpu::RenderPass<'a> {
    let attachments = colors
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        })
        .collect::<Vec<_>>();
    let timestamp_writes = timer.as_mut().map(|t| {
        let i = t.next;
        t.next += 2;
        wgpu::RenderPassTimestampWrites {
            query_set: t.queries,
            beginning_of_pass_write_index: Some(i),
            end_of_pass_write_index: Some(i + 1),
        }
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &attachments,
        depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
