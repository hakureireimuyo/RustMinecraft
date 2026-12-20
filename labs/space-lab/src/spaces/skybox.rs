use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::camera::OrbitCamera;
use crate::cli::LabOptions;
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

pub struct SkyboxSpace {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    camera: OrbitCamera,
    last_time: f32,
}

impl SkyboxSpace {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, options: &LabOptions) -> Self {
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

        let mut camera = OrbitCamera::new(Vec3::ZERO, 8.0, 58.0, -20.0, 65.0);
        apply_camera_options(&mut camera, options);
        Self {
            pipeline,
            bind_group,
            uniform,
            camera,
            last_time: options
                .time_seconds
                .unwrap_or_else(|| crate::space::SpaceKind::Skybox.default_time()),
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

fn apply_camera_options(camera: &mut OrbitCamera, options: &LabOptions) {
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
}
