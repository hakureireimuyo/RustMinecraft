mod model;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};
use model::{BASE_HEIGHT, CloudVertex, GRID_X, GRID_Y, GRID_Z, build_scene};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.20,
    g: 0.36,
    b: 0.56,
    a: 1.0,
};
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];

pub(super) const NAME: &str = "block-cloud";
pub(super) const DESCRIPTION: &str = "方块云结构：种子生成的体素云原型与近景摆放";
pub(super) const HELP: &str =
    "  block-cloud --seed --count --erosion --yaw --pitch --distance --fov --target
    --count 为摆放的云数（1–5，默认 1）；--erosion 为顶部侵蚀强度（0–1，默认 0.35）。
    每朵云按 4 / 2 / 1 单位三级方块嵌套；多朵按种子 seed, seed+1, … 横排摆放。
    space-lab capture block-cloud --seed 7 --width 640 --height 360";

#[derive(Clone, Debug, PartialEq)]
pub struct BlockCloudConfig {
    pub seed: u32,
    pub count: u32,
    pub erosion: f32,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
}

impl Default for BlockCloudConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            count: 1,
            erosion: 0.35,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl BlockCloudConfig {
    pub(super) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(BlockCloudSpace::new(gpu, format, common, self)?))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--count" => {
                    config.count = arguments::u32_value(flag, value)?;
                    if !(1..=5).contains(&config.count) {
                        return Err(format!("`--count` 需要在 1..=5 内，收到 `{value}`"));
                    }
                }
                "--erosion" => config.erosion = arguments::ranged_f32(flag, value, 0.0, 1.0)?,
                "--yaw" => config.yaw = Some(arguments::finite(flag, value)?),
                "--pitch" => config.pitch = Some(arguments::ranged_f32(flag, value, -85.0, 85.0)?),
                "--distance" => {
                    config.distance = Some(arguments::ranged_f32(flag, value, 0.1, 10_000.0)?)
                }
                "--fov" => config.fov = Some(arguments::ranged_f32(flag, value, 10.0, 140.0)?),
                "--target" => config.target = Some(arguments::target(value)?),
                other => {
                    return Err(format!(
                        "block-cloud 不接受选项 `{other}`；它不读取游戏地形、天气或云设置"
                    ));
                }
            }
        }
        Ok(config)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlockCloudUniform {
    view_projection: [[f32; 4]; 4],
}

pub struct BlockCloudSpace {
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

impl BlockCloudSpace {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
        config: &BlockCloudConfig,
    ) -> Result<Self, String> {
        let scene = build_scene(config.seed, config.count, config.erosion);
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-uniform"),
            size: std::mem::size_of::<BlockCloudUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-block-cloud-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("block_cloud.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-block-cloud-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<CloudVertex>() as u64,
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
            label: Some("space-lab-block-cloud-vertices"),
            contents: bytemuck::cast_slice(&scene.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("space-lab-block-cloud-indices"),
            contents: bytemuck::cast_slice(&scene.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let index_count = u32::try_from(scene.indices.len())
            .map_err(|_| "方块云实验的索引数超出 u32 范围".to_string())?;
        let stats_summary = format_scene_summary(
            config,
            &scene.clouds,
            scene.vertices.len(),
            scene.indices.len() / 3,
        );
        log::info!("{stats_summary}");

        let target =
            config
                .target
                .map(Vec3::from_array)
                .unwrap_or(Vec3::new(0.0, BASE_HEIGHT + 8.5, 0.0));
        let distance = 65.0 + 43.0 * (config.count.saturating_sub(1)) as f32;
        let mut camera = OrbitCamera::new(target, distance, 24.0, -10.0, 45.0);
        arguments::apply_camera(
            &mut camera,
            config.yaw,
            config.pitch,
            config.distance,
            config.fov,
            config.target,
        );
        let depth_view = create_depth_view(device, common.width, common.height);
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

fn format_scene_summary(
    config: &BlockCloudConfig,
    clouds: &[model::CloudStats],
    vertices: usize,
    triangles: usize,
) -> String {
    let clouds_summary: Vec<String> = clouds
        .iter()
        .enumerate()
        .map(|(index, stats)| {
            format!(
                "{}:blocks={}(coarse={},medium={},fine={}),faces={},top={:.0}",
                config.seed.wrapping_add(index as u32),
                stats.blocks,
                stats.coarse_blocks,
                stats.medium_blocks,
                stats.fine_blocks,
                stats.faces,
                stats.top_height
            )
        })
        .collect();
    format!(
        "experiment=block-cloud hypothesis=seeded_block_cloud seed={} count={} erosion={:.3} grid={}x{}x{} base_y={:.1} clouds=[{}] vertices={} triangles={}",
        config.seed,
        config.count,
        config.erosion,
        GRID_X,
        GRID_Y,
        GRID_Z,
        BASE_HEIGHT,
        clouds_summary.join(";"),
        vertices,
        triangles
    )
}

impl Space for BlockCloudSpace {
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
        let uniform = BlockCloudUniform {
            view_projection: frame.camera.view_projection(aspect).to_cols_array_2d(),
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-block-cloud-pass"),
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
            label: Some("space-lab-block-cloud-depth"),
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
            "block-cloud",
            "--seed",
            "11",
            "--count",
            "2",
            "--erosion",
            "0.6",
            "--width",
            "640",
            "--height",
            "360",
        ])
        .unwrap();
        let Command::Capture(invocation) = command else {
            panic!("expected capture");
        };
        let ExperimentConfig::BlockCloud(config) = invocation.experiment else {
            panic!("expected block-cloud config");
        };
        assert_eq!(config.seed, 11);
        assert_eq!(config.count, 2);
        assert!((config.erosion - 0.6).abs() < f32::EPSILON);
        assert!(parse(["capture", "block-cloud", "--count", "0"]).is_err());
        assert!(parse(["capture", "block-cloud", "--count", "6"]).is_err());
        assert!(parse(["capture", "block-cloud", "--erosion", "-0.1"]).is_err());
        assert!(parse(["capture", "block-cloud", "--erosion", "1.1"]).is_err());
        assert!(parse(["capture", "block-cloud", "--time", "12"]).is_err());
    }
}
