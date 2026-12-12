//! One material library shared by every terrain source and render mode.
pub mod gpu;
pub mod mipmap;
mod source;

use bytemuck::{Pod, Zeroable};
use image::RgbaImage;
use wgpu::util::DeviceExt;

/// Indexed by block ID * 6 + face. Same layout as MaterialFace in WGSL.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FaceBinding {
    layer: u32,
    resolution: u32,
    height: u32,
    normal_ao: u32,
}

pub struct MaterialLibrary {
    colors: Vec<RgbaImage>,
    normals: Vec<RgbaImage>,
    surfaces: Vec<RgbaImage>,
    faces: Vec<FaceBinding>,
}

impl MaterialLibrary {
    pub fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        let sampler = gpu::sampler(device);
        let color = gpu::upload(
            device,
            queue,
            &self.colors,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let normal = gpu::upload(
            device,
            queue,
            &self.normals,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let surface = gpu::upload(
            device,
            queue,
            &self.surfaces,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let faces = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("block-face-materials"),
            contents: bytemuck::cast_slice(&self.faces),
            usage: wgpu::BufferUsages::STORAGE,
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("block-materials"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&normal),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&surface),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: faces.as_entire_binding(),
                },
            ],
        })
    }
}
