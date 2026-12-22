use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};

static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(super) const NAME: &str = "far-cloud";
pub(super) const DESCRIPTION: &str = "极远低空体积云：同一片云的三层纵深与受光";
pub(super) const HELP: &str = "  far-cloud --seed --layer all|1|2|3|1+3 --model domes|dynclouds --sun-azimuth --sun-elevation --haze --warmth --detail --bump --exposure --yaw --pitch --distance --fov --target（view 按 N 换种子）
    第一层最远，第二层为云体中段，第三层最近。用 1+3 和 all 对照第二层的作用。
    --bump 调整亮面和过渡面的细小起伏，范围 0 至 2，默认 1，设为 0 关闭。
    --model dynclouds 在三层截面上试 Inigo Quilez 的 2D 动态云算法（默认 domes 为椭球云冠）。
    space-lab capture far-cloud --seed 7 --sun-azimuth -146 --sun-elevation 42";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Layer {
    All,
    First,
    Second,
    Third,
    WithoutMiddle,
}

impl Layer {
    fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::First => "1",
            Self::Second => "2",
            Self::Third => "3",
            Self::WithoutMiddle => "1+3",
        }
    }

    fn visibility(self) -> [f32; 3] {
        match self {
            Self::All => [1.0, 1.0, 1.0],
            Self::First => [1.0, 0.0, 0.0],
            Self::Second => [0.0, 1.0, 0.0],
            Self::Third => [0.0, 0.0, 1.0],
            Self::WithoutMiddle => [1.0, 0.0, 1.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Model {
    Domes,
    DynamicClouds,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Self::Domes => "domes",
            Self::DynamicClouds => "dynclouds",
        }
    }

    fn flag(self) -> f32 {
        match self {
            Self::Domes => 0.0,
            Self::DynamicClouds => 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FarCloudConfig {
    pub seed: u32,
    layer: Layer,
    model: Model,
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub haze: f32,
    pub warmth: f32,
    pub detail: f32,
    pub bump: f32,
    pub exposure: f32,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
}

impl Default for FarCloudConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            layer: Layer::All,
            model: Model::Domes,
            sun_azimuth: -146.0,
            sun_elevation: 42.0,
            haze: 1.0,
            warmth: 1.0,
            detail: 1.0,
            bump: 1.0,
            exposure: 1.0,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl FarCloudConfig {
    pub(super) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        _common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(FarCloudSpace::new(gpu, format, self)))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--layer" => {
                    config.layer = match value {
                        "all" => Layer::All,
                        "1" => Layer::First,
                        "2" => Layer::Second,
                        "3" => Layer::Third,
                        "1+3" => Layer::WithoutMiddle,
                        _ => {
                            return Err(format!(
                                "--layer 收到 {value}，请用 1、2、3（从远到近）、1+3（去掉中层）或 all（全部）"
                            ));
                        }
                    }
                }
                "--model" => {
                    config.model = match value {
                        "domes" => Model::Domes,
                        "dynclouds" => Model::DynamicClouds,
                        _ => {
                            return Err(format!(
                                "--model 收到 {value}，请用 domes（三截面椭球云冠）或 dynclouds（Quilez 的二维动态云算法）"
                            ));
                        }
                    }
                }
                "--sun-azimuth" => {
                    config.sun_azimuth = arguments::ranged_f32(flag, value, -180.0, 180.0)?
                }
                "--sun-elevation" => {
                    config.sun_elevation = arguments::ranged_f32(flag, value, 3.0, 85.0)?
                }
                "--haze" => config.haze = arguments::ranged_f32(flag, value, 0.0, 1.5)?,
                "--warmth" => config.warmth = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--detail" => config.detail = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--bump" => config.bump = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--exposure" => config.exposure = arguments::ranged_f32(flag, value, 0.25, 3.0)?,
                "--yaw" => config.yaw = Some(arguments::finite(flag, value)?),
                "--pitch" => config.pitch = Some(arguments::ranged_f32(flag, value, -85.0, 85.0)?),
                "--distance" => {
                    config.distance = Some(arguments::ranged_f32(flag, value, 0.1, 10_000.0)?)
                }
                "--fov" => config.fov = Some(arguments::ranged_f32(flag, value, 10.0, 140.0)?),
                "--target" => config.target = Some(arguments::target(value)?),
                other => {
                    return Err(format!(
                        "far-cloud 不接受选项 `{other}`；用 --layer 选择云层，用 --sun-azimuth 和 --sun-elevation 设置日照"
                    ));
                }
            }
        }
        Ok(config)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FarCloudUniform {
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    // tan(fov_y / 2), aspect
    view: [f32; 2],
    // Sun azimuth and elevation in radians.
    light: [f32; 2],
    // haze, warmth, detail, exposure
    controls: [f32; 4],
    // Two seed-dependent noise offsets.
    seed: [f32; 4],
    // Visibility in compositing order, farthest first.
    layers: [f32; 3],
    bump: f32,
    // x selects the algorithm (0 domes, 1 Quilez dynamic clouds); yzw pad to 16 bytes.
    model: [f32; 4],
}

pub struct FarCloudSpace {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    camera: OrbitCamera,
    controls: [f32; 4],
    bump: f32,
    layer: Layer,
    model: Model,
    seed_value: u32,
    seed: [f32; 4],
    sun_azimuth: f32,
    sun_elevation: f32,
}

impl FarCloudSpace {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, config: &FarCloudConfig) -> Self {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-far-cloud-layout"),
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
            label: Some("space-lab-far-cloud-uniform"),
            size: std::mem::size_of::<FarCloudUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-far-cloud-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-far-cloud-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-far-cloud-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("far_cloud.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-far-cloud-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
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

        let mut camera = OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, -17.6, 55.0);
        arguments::apply_camera(
            &mut camera,
            config.yaw,
            config.pitch,
            config.distance,
            config.fov,
            config.target,
        );
        Self {
            pipeline,
            bind_group,
            uniform,
            camera,
            controls: [config.haze, config.warmth, config.detail, config.exposure],
            bump: config.bump,
            layer: config.layer,
            model: config.model,
            seed_value: config.seed,
            seed: seed_uniforms(config.seed),
            sun_azimuth: config.sun_azimuth,
            sun_elevation: config.sun_elevation,
        }
    }
}

impl Space for FarCloudSpace {
    fn camera(&self) -> OrbitCamera {
        self.camera
    }

    fn camera_mut(&mut self) -> &mut OrbitCamera {
        &mut self.camera
    }

    fn resize(&mut self, _gpu: &Gpu, _width: u32, _height: u32) {}

    fn zoom(&mut self, scroll: f64) {
        self.camera.fov_y =
            (self.camera.fov_y * ((-scroll * 0.0018) as f32).exp()).clamp(10.0, 110.0);
    }

    fn extra_controls(&self) -> &'static str {
        " | N random"
    }

    fn key_pressed(&mut self, key: winit::keyboard::KeyCode) -> bool {
        if key != winit::keyboard::KeyCode::KeyN {
            return false;
        }
        self.seed_value = random_seed();
        self.seed = seed_uniforms(self.seed_value);
        true
    }

    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String> {
        let (forward, right, up) = frame.camera.basis();
        let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
        let uniform = FarCloudUniform {
            forward: forward.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            view: [(frame.camera.fov_y.to_radians() * 0.5).tan(), aspect],
            light: [
                self.sun_azimuth.to_radians(),
                self.sun_elevation.to_radians(),
            ],
            controls: self.controls,
            seed: self.seed,
            layers: self.layer.visibility(),
            bump: self.bump,
            model: [self.model.flag(), 0.0, 0.0, 0.0],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-far-cloud-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    fn summary(&self) -> String {
        format!(
            "experiment=far-cloud hypothesis=distant_cloud_shells layer={} model={} seed={} band_elevation=0.25..7.50 ring_cells=48 depth_slices=3 sun_azimuth={:.1} sun_elevation={:.1} haze={:.3} warmth={:.3} detail={:.3} bump={:.3} exposure={:.3} yaw={:.1} pitch={:.1} fov={:.1}",
            self.layer.name(),
            self.model.name(),
            self.seed_value,
            self.sun_azimuth,
            self.sun_elevation,
            self.controls[0],
            self.controls[1],
            self.controls[2],
            self.bump,
            self.controls[3],
            self.camera.yaw,
            self.camera.pitch,
            self.camera.fov_y
        )
    }
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn seed_uniforms(seed: u32) -> [f32; 4] {
    let mut state = u64::from(seed) ^ 0x6A09_E667_F3BC_C909;
    std::array::from_fn(|_| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let bits = splitmix64(state) >> 40;
        bits as f32 / 16_777_216.0
    })
}

fn random_seed() -> u32 {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let counter = RANDOM_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = splitmix64(
        time ^ counter.wrapping_mul(0xD1B5_4A32_D192_ED03) ^ u64::from(std::process::id()),
    );
    (mixed >> 32) as u32
}

#[cfg(test)]
mod tests;
