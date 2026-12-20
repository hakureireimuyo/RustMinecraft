pub mod preview;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use mc_terrain::surface::ColumnStep;

use crate::camera::OrbitCamera;
use crate::cli::LabOptions;
use crate::gpu::Gpu;
use crate::space::{Space, SpaceFrame};

use self::preview::{TerrainPreviewSettings, TerrainVertex, build_preview};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.20,
    g: 0.36,
    b: 0.62,
    a: 1.0,
};
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TerrainUniform {
    view_projection: [[f32; 4]; 4],
    sun_direction: [f32; 4],
    camera_position: [f32; 4],
    fog_color: [f32; 4],
    params: [f32; 4],
}

pub struct TerrainSpace {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    depth_view: wgpu::TextureView,
    target_format: wgpu::TextureFormat,
    camera: OrbitCamera,
    stats_summary: String,
}

impl TerrainSpace {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        options: &LabOptions,
    ) -> Result<Self, String> {
        let settings = TerrainPreviewSettings {
            seed: options.seed.unwrap_or(mc_terrain::terrain::WORLD_SEED),
            world_height: options
                .world_height
                .unwrap_or(mc_terrain::units::DEFAULT_WORLD_HEIGHT),
            biome: options.biome.flatten(),
            persistence: options.persistence.unwrap_or(0.5),
            wobble: options.wobble.unwrap_or(true),
            size_multiplier: options.size_multiplier.unwrap_or(1),
            column_step: options
                .generation_step
                .and_then(ColumnStep::from_step)
                .unwrap_or(ColumnStep::Four),
        };
        let preview = build_preview(settings);
        if preview.indices.is_empty() {
            return Err(format!(
                "地形预览没有生成任何表面（seed={}）；请检查生成参数",
                settings.seed
            ));
        }
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-terrain-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-terrain-uniform"),
            size: std::mem::size_of::<TerrainUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-terrain-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-terrain-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-terrain-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../terrain.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-terrain-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TerrainVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &VERTEX_ATTRIBUTES,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        use wgpu::util::DeviceExt;
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("space-lab-terrain-vertices"),
            contents: bytemuck::cast_slice(&preview.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("space-lab-terrain-indices"),
            contents: bytemuck::cast_slice(&preview.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let index_count = u32::try_from(preview.indices.len())
            .map_err(|_| "地形预览索引数超出 u32 范围".to_string())?;
        let stats = preview.stats;
        let span = f32::from(stats.max_height.saturating_sub(stats.min_height)).max(1.0);
        let mut camera = OrbitCamera::new(
            Vec3::new(0.0, f32::from(stats.min_height) + span * 0.45, 0.0),
            stats.blocks_across as f32 * 1.05,
            35.0,
            32.0,
            55.0,
        );
        camera.yaw = options.yaw.unwrap_or(camera.yaw).rem_euclid(360.0);
        camera.pitch = options.pitch.unwrap_or(camera.pitch).clamp(-85.0, 85.0);
        camera.distance = options
            .distance
            .unwrap_or(camera.distance)
            .clamp(0.1, 10_000.0);
        camera.fov_y = options.fov.unwrap_or(camera.fov_y).clamp(10.0, 140.0);
        if let Some(target) = options.target {
            camera.target = Vec3::from_array(target);
        }
        let depth_view = create_depth_view(device, options.width, options.height);
        let stats_summary = stats.summary();
        log::info!("{stats_summary}");
        Ok(Self {
            pipeline,
            bind_group,
            uniform,
            vertices,
            indices,
            index_count,
            depth_view,
            target_format: format,
            camera,
            stats_summary,
        })
    }
}

impl Space for TerrainSpace {
    fn camera(&self) -> OrbitCamera {
        self.camera
    }

    fn camera_mut(&mut self) -> &mut OrbitCamera {
        &mut self.camera
    }

    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.depth_view = create_depth_view(&gpu.device, width, height);
    }

    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String> {
        let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
        let sun = sun_direction(frame.time_seconds);
        let eye = frame.camera.eye();
        let near_fog = frame.camera.distance * 1.45;
        let uniform = TerrainUniform {
            view_projection: frame.camera.view_projection(aspect).to_cols_array_2d(),
            sun_direction: sun.extend(0.0).to_array(),
            camera_position: eye.extend(1.0).to_array(),
            fog_color: [0.20, 0.36, 0.62, 1.0],
            params: [near_fog, near_fog * 2.6, 1.15, 0.0],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-terrain-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR_COLOR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
        Ok(())
    }

    fn summary(&self) -> String {
        format!(
            "{} target_format={:?} yaw={:.1} pitch={:.1} distance={:.1} fov={:.1}",
            self.stats_summary,
            self.target_format,
            self.camera.yaw,
            self.camera.pitch,
            self.camera.distance,
            self.camera.fov_y
        )
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("space-lab-terrain-depth"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn sun_direction(time_seconds: f32) -> Vec3 {
    let phase = time_seconds.rem_euclid(86_400.0) / 86_400.0 * std::f32::consts::TAU;
    Vec3::new(phase.cos() * 0.78, phase.sin() * 0.95, -0.25).normalize()
}
