use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};

static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(super) const NAME: &str = "cloud-layer";
pub(super) const DESCRIPTION: &str = "全景体积云层：视线穿层积分、太阳方向自遮蔽与 360° 连续";
pub(super) const HELP: &str = "  cloud-layer --seed --coverage --haze --warmth --detail --steps --exposure --yaw --pitch --distance --fov --target（view 按 N 换种子）
    space-lab capture cloud-layer --seed 7 --coverage 0.55 --haze 0.85 --yaw 0 --pitch -10 --fov 65";

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLayerConfig {
    pub seed: u32,
    pub coverage: f32,
    pub haze: f32,
    pub warmth: f32,
    pub detail: f32,
    pub steps: u32,
    pub exposure: f32,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
}

impl Default for CloudLayerConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            coverage: 0.55,
            haze: 0.85,
            warmth: 1.0,
            detail: 1.0,
            steps: 64,
            exposure: 1.0,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl CloudLayerConfig {
    pub(super) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        _common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(CloudLayerSpace::new(gpu, format, self)))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--coverage" => config.coverage = arguments::ranged_f32(flag, value, 0.0, 1.0)?,
                "--haze" => config.haze = arguments::ranged_f32(flag, value, 0.0, 1.5)?,
                "--warmth" => config.warmth = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--detail" => config.detail = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--steps" => {
                    let steps = arguments::u32_value(flag, value)?;
                    if !(8..=64).contains(&steps) {
                        return Err(format!("`--steps` 需要在 8..=64 内，收到 `{value}`"));
                    }
                    config.steps = steps;
                }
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
                        "cloud-layer 不接受选项 `{other}`；它只验证固定光向下的穿层积分，不读取时间、天气或地形参数"
                    ));
                }
            }
        }
        Ok(config)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CloudLayerUniform {
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    view: [f32; 4],
    controls: [f32; 4],
    raymarch: [f32; 4],
    seed: [f32; 4],
}

pub struct CloudLayerSpace {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    camera: OrbitCamera,
    controls: [f32; 4],
    raymarch: [f32; 4],
    steps: u32,
    seed_value: u32,
    seed: [f32; 4],
}

impl CloudLayerSpace {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, config: &CloudLayerConfig) -> Self {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-cloud-layer-layout"),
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
            label: Some("space-lab-cloud-layer-uniform"),
            size: std::mem::size_of::<CloudLayerUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-cloud-layer-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-cloud-layer-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-cloud-layer-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cloud_layer.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-cloud-layer-pipeline"),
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

        let mut camera = OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, -10.0, 65.0);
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
            controls: [config.coverage, config.haze, config.warmth, config.exposure],
            raymarch: [config.detail, config.steps as f32, 0.0, 0.0],
            steps: config.steps,
            seed_value: config.seed,
            seed: seed_uniforms(config.seed),
        }
    }
}

impl Space for CloudLayerSpace {
    fn camera(&self) -> OrbitCamera {
        self.camera
    }

    fn camera_mut(&mut self) -> &mut OrbitCamera {
        &mut self.camera
    }

    fn resize(&mut self, _gpu: &Gpu, _width: u32, _height: u32) {}

    fn zoom(&mut self, scroll: f64) {
        self.camera.fov_y =
            (self.camera.fov_y * ((-scroll * 0.0018) as f32).exp()).clamp(10.0, 140.0);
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
        let uniform = CloudLayerUniform {
            forward: forward.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            view: [
                (frame.camera.fov_y.to_radians() * 0.5).tan(),
                aspect,
                0.0,
                0.0,
            ],
            controls: self.controls,
            raymarch: self.raymarch,
            seed: self.seed,
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-cloud-layer-pass"),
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
            "experiment=cloud-layer hypothesis=ray_integrated_panorama_cloud_layer layer=far seed={} coverage={:.3} detail={:.3} steps={} haze={:.3} warmth={:.3} exposure={:.3} yaw={:.1} pitch={:.1} fov={:.1}",
            self.seed_value,
            self.controls[0],
            self.raymarch[0],
            self.steps,
            self.controls[1],
            self.controls[2],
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
mod tests {
    use super::*;

    #[test]
    fn seed_maps_to_reproducible_random_controls_and_new_seeds_differ() {
        let fixed = seed_uniforms(7);
        assert_eq!(fixed, seed_uniforms(7));
        assert_ne!(fixed, seed_uniforms(8));
        assert!(fixed.iter().all(|value| (0.0..1.0).contains(value)));
    }

    #[test]
    fn cli_options() {
        use crate::cli::{Command, parse};
        use crate::experiments::ExperimentConfig;
        let Command::Capture(invocation) = parse([
            "capture",
            "cloud-layer",
            "--seed",
            "91",
            "--coverage",
            "0.8",
            "--steps",
            "32",
        ])
        .unwrap() else {
            panic!("expected capture");
        };
        let ExperimentConfig::CloudLayer(config) = invocation.experiment else {
            panic!("expected cloud-layer");
        };
        assert_eq!(config.seed, 91);
        assert_eq!(config.coverage, 0.8);
        assert_eq!(config.steps, 32);
        assert_eq!(config.haze, CloudLayerConfig::default().haze);
        for bad in [
            vec!["--coverage", "1.1"],
            vec!["--steps", "7"],
            vec!["--steps", "65"],
            vec!["--time", "12"],
        ] {
            assert!(
                parse(
                    std::iter::once("capture".to_string())
                        .chain(std::iter::once("cloud-layer".to_string()))
                        .chain(bad.iter().map(|value| value.to_string()))
                        .collect::<Vec<_>>()
                        .iter()
                        .map(String::as_str)
                )
                .is_err()
            );
        }
    }
}
