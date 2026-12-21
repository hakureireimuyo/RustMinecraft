mod field;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};

use field::{TerrainVertex, build_field};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.022,
    g: 0.032,
    b: 0.050,
    a: 1.0,
};
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];

pub(super) const NAME: &str = "terrain";
pub(super) const DESCRIPTION: &str = "独立高度场实验：固定光照，只让频率、脊线与域扭曲等假设变化";
pub(super) const HELP: &str = "  terrain --seed --cells --extent --relief --frequency --octaves --persistence --lacunarity --ridge --warp --yaw --pitch --distance --fov --target
    space-lab capture terrain --seed 42 --cells 128 --ridge 0.65";

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainConfig {
    pub seed: u32,
    pub cells: u32,
    pub extent: f32,
    pub relief: f32,
    pub frequency: f32,
    pub octaves: u32,
    pub persistence: f32,
    pub lacunarity: f32,
    pub ridge: f32,
    pub warp: f32,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
}

impl Default for TerrainConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            cells: 128,
            extent: 256.0,
            relief: 120.0,
            frequency: 2.2,
            octaves: 5,
            persistence: 0.5,
            lacunarity: 2.0,
            ridge: 0.65,
            warp: 0.25,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl TerrainConfig {
    pub(super) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(TerrainSpace::new(gpu, format, common, self)?))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--cells" => {
                    config.cells = arguments::u32_value(flag, value)?;
                    if !(16..=512).contains(&config.cells) {
                        return Err(format!("`--cells` 需要在 16..=512 内，收到 `{value}`"));
                    }
                }
                "--extent" => config.extent = arguments::ranged_f32(flag, value, 32.0, 4096.0)?,
                "--relief" => config.relief = arguments::ranged_f32(flag, value, 1.0, 2048.0)?,
                "--frequency" => config.frequency = arguments::ranged_f32(flag, value, 0.1, 32.0)?,
                "--octaves" => {
                    config.octaves = arguments::u32_value(flag, value)?;
                    if !(1..=8).contains(&config.octaves) {
                        return Err(format!("`--octaves` 需要在 1..=8 内，收到 `{value}`"));
                    }
                }
                "--persistence" => {
                    config.persistence = arguments::ranged_f32(flag, value, 0.0, 1.0)?
                }
                "--lacunarity" => config.lacunarity = arguments::ranged_f32(flag, value, 1.0, 4.0)?,
                "--ridge" => config.ridge = arguments::ranged_f32(flag, value, 0.0, 1.0)?,
                "--warp" => config.warp = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--yaw" => config.yaw = Some(arguments::finite(flag, value)?),
                "--pitch" => config.pitch = Some(arguments::ranged_f32(flag, value, -85.0, 85.0)?),
                "--distance" => {
                    config.distance = Some(arguments::ranged_f32(flag, value, 0.1, 10_000.0)?)
                }
                "--fov" => config.fov = Some(arguments::ranged_f32(flag, value, 10.0, 140.0)?),
                "--target" => config.target = Some(arguments::target(value)?),
                other => {
                    return Err(format!(
                        "terrain 不接受选项 `{other}`；它不读取游戏时间、天气、群系或生产地形配置"
                    ));
                }
            }
        }
        Ok(config)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TerrainUniform {
    view_projection: [[f32; 4]; 4],
    light_direction: [f32; 4],
    camera_position: [f32; 4],
    fog_color: [f32; 4],
    // fog_start, fog_end, exposure, reference_relief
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
    reference_relief: f32,
}

impl TerrainSpace {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
        config: &TerrainConfig,
    ) -> Result<Self, String> {
        let field = build_field(config);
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
            source: wgpu::ShaderSource::Wgsl(include_str!("terrain.wgsl").into()),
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
            contents: bytemuck::cast_slice(&field.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("space-lab-terrain-indices"),
            contents: bytemuck::cast_slice(&field.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let index_count = u32::try_from(field.indices.len())
            .map_err(|_| "地形实验索引数超出 u32 范围".to_string())?;
        let stats = field.stats;
        let mut camera = OrbitCamera::new(
            Vec3::new(0.0, stats.mean_height * 0.45, 0.0),
            config.extent * 1.08,
            32.0,
            30.0,
            55.0,
        );
        arguments::apply_camera(
            &mut camera,
            config.yaw,
            config.pitch,
            config.distance,
            config.fov,
            config.target,
        );
        let depth_view = create_depth_view(device, common.width, common.height);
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
            reference_relief: config.relief,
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
        let eye = frame.camera.eye();
        let near_fog = frame.camera.distance * 1.45;
        let light = Vec3::new(-0.45, 0.78, 0.43).normalize();
        let uniform = TerrainUniform {
            view_projection: frame.camera.view_projection(aspect).to_cols_array_2d(),
            light_direction: light.extend(0.0).to_array(),
            camera_position: eye.extend(1.0).to_array(),
            fog_color: [0.022, 0.032, 0.050, 1.0],
            params: [near_fog, near_fog * 2.8, 1.1, self.reference_relief],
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
            "{} target_format={:?} yaw={:.1} pitch={:.1} distance={:.1} fov={:.1} target={},{},{}",
            self.stats_summary,
            self.target_format,
            self.camera.yaw,
            self.camera.pitch,
            self.camera.distance,
            self.camera.fov_y,
            self.camera.target.x,
            self.camera.target.y,
            self.camera.target.z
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

#[cfg(test)]
mod tests {
    #[test]
    fn cli_options() {
        use crate::cli::{Command, parse};
        use crate::experiments::ExperimentConfig;
        let command = parse([
            "capture",
            "terrain",
            "--seed",
            "42",
            "--cells",
            "96",
            "--ridge",
            "0.8",
            "--width",
            "640",
            "--output",
            "captures/lab/test.png",
        ])
        .unwrap();
        let Command::Capture(invocation) = command else {
            panic!("expected capture");
        };
        assert_eq!(invocation.common.width, 640);
        assert_eq!(invocation.common.height, 720);
        let ExperimentConfig::Terrain(config) = invocation.experiment else {
            panic!("expected terrain config");
        };
        assert_eq!(config.seed, 42);
        assert_eq!(config.cells, 96);
        assert_eq!(config.ridge, 0.8);

        assert!(parse(["capture", "terrain", "--cells", "99999"]).is_err());
        assert!(parse(["capture", "terrain", "--octaves", "0"]).is_err());
        assert!(parse(["capture", "terrain", "--time", "12"]).is_err());
    }
}
