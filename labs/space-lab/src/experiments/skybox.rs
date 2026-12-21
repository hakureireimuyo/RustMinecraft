use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{Space, SpaceFrame};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SkyUniform {
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    view: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkyboxConfig {
    pub time_seconds: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub fov: f32,
    pub target: [f32; 3],
}

impl Default for SkyboxConfig {
    fn default() -> Self {
        Self {
            time_seconds: 30_600.0,
            yaw: 58.0,
            pitch: -20.0,
            distance: 8.0,
            fov: 65.0,
            target: [0.0, 0.0, 0.0],
        }
    }
}

impl SkyboxConfig {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--time" => config.time_seconds = arguments::finite(flag, value)?,
                "--yaw" => config.yaw = arguments::finite(flag, value)?,
                "--pitch" => config.pitch = arguments::ranged_f32(flag, value, -85.0, 85.0)?,
                "--distance" => {
                    config.distance = arguments::ranged_f32(flag, value, 0.1, 10_000.0)?
                }
                "--fov" => config.fov = arguments::ranged_f32(flag, value, 10.0, 140.0)?,
                "--target" => config.target = arguments::target(value)?,
                other => {
                    return Err(format!(
                        "skybox 不接受选项 `{other}`；它只验证天空，不读取地形或天气参数"
                    ));
                }
            }
        }
        Ok(config)
    }
}

pub struct SkyboxSpace {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    camera: OrbitCamera,
    last_time: f32,
}

impl SkyboxSpace {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, config: &SkyboxConfig) -> Self {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-sky-layout"),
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
            label: Some("space-lab-sky-uniform"),
            size: std::mem::size_of::<SkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-sky-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-sky-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-sky-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("skybox.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-sky-pipeline"),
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

        let mut camera = OrbitCamera::new(
            Vec3::from_array(config.target),
            config.distance,
            config.yaw,
            config.pitch,
            config.fov,
        );
        arguments::apply_camera(
            &mut camera,
            Some(config.yaw),
            Some(config.pitch),
            Some(config.distance),
            Some(config.fov),
            Some(config.target),
        );
        Self {
            pipeline,
            bind_group,
            uniform,
            camera,
            last_time: config.time_seconds,
        }
    }
}

impl Space for SkyboxSpace {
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

    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String> {
        let (forward, right, up) = frame.camera.basis();
        let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
        let uniform = SkyUniform {
            forward: forward.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            view: [
                (frame.camera.fov_y.to_radians() * 0.5).tan(),
                aspect,
                frame.time_seconds.rem_euclid(86_400.0),
                1.05,
            ],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.last_time = uniform.view[2];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-sky-pass"),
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
            "space=skybox algorithm=ray_mapped_procedural_dome time={:.1}s yaw={:.1} pitch={:.1} fov={:.1}",
            self.last_time, self.camera.yaw, self.camera.pitch, self.camera.fov_y
        )
    }
}
