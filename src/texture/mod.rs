//! One material library shared by every terrain source and render mode.
pub mod gpu;
pub mod mipmap;
mod model_vertices;
pub mod roster;
mod source;
pub mod v2;
pub(crate) use source::discover_packs;

use bytemuck::{Pod, Zeroable};
use image::RgbaImage;
use wgpu::util::DeviceExt;

/// Indexed by block ID * 6 + face. Same layout as MaterialFace in WGSL.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct FaceBinding {
    layer: u32,
    resolution: u32,
    height: u32,
    normal_ao: u32,
    fallback: u32,
    glass: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackStatus {
    Loaded,
    Skipped(String),
}

#[derive(Clone, Debug)]
pub struct PackReport {
    pub root: std::path::PathBuf,
    pub status: PackStatus,
    /// 这个资源库实际改动的已注册方块面数。
    pub bound_faces: usize,
}

/// 记录实际生效的材质资源库、绑定面和回退原因，供日志与验收核对。
#[derive(Clone, Debug, Default)]
pub struct MaterialReport {
    pub packs: Vec<PackReport>,
    pub total_faces: usize,
    pub bound_faces: usize,
    pub fallback_faces: usize,
    pub layers: usize,
    pub tile_size: u32,
    pub height_faces: usize,
    pub normal_ao_faces: usize,
}

impl MaterialReport {
    pub fn skipped_packs(&self) -> usize {
        self.packs.len() - self.loaded_packs().count()
    }

    pub fn loaded_packs(&self) -> impl Iterator<Item = &PackReport> {
        self.packs
            .iter()
            .filter(|p| matches!(p.status, PackStatus::Loaded))
    }
}

#[derive(Clone, Debug)]
pub struct MaterialLibrary {
    colors: Vec<RgbaImage>,
    normals: Vec<RgbaImage>,
    surfaces: Vec<RgbaImage>,
    emissives: Vec<RgbaImage>,
    faces: Vec<FaceBinding>,
    report: MaterialReport,
}

impl MaterialLibrary {
    /// Render fixtures share the process-wide built-in mesh slots, not local development packs.
    #[cfg(test)]
    pub(crate) fn builtins() -> Self {
        let names: Vec<_> = crate::world::block::names().collect();
        let slots = &crate::world::block::mesh_library().materials;
        let (set, _) = crate::assets::pack::PackSet::open(&[], true).unwrap();
        v2::compile_set(&names, &set, &[], slots).unwrap().0
    }

    pub fn report(&self) -> &MaterialReport {
        &self.report
    }

    pub fn gpu_bytes_estimate(&self) -> u64 {
        let Some(first) = self.colors.first() else {
            return 0;
        };
        let mut side = u64::from(first.width());
        let mut pixels_per_layer = 0u64;
        loop {
            pixels_per_layer += side * side;
            if side <= 1 {
                break;
            }
            side = (side / 2).max(1);
        }
        let layers = self.colors.len() as u64;
        layers * pixels_per_layer * 4 * 4
    }

    pub fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        poses: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let sampler = gpu::sampler(device);
        let anisotropy = crate::config::anisotropy();
        let linear_sampler = gpu::linear_sampler(device, anisotropy);
        log::info!("材质采样器: 近景最近邻，斜视全线性三线性 {anisotropy}x 各向异性");
        let color = gpu::upload(
            device,
            queue,
            &self.colors,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            mipmap::Kind::Color,
        );
        let normal = gpu::upload(
            device,
            queue,
            &self.normals,
            wgpu::TextureFormat::Rgba8Unorm,
            mipmap::Kind::NormalHeight,
        );
        let surface = gpu::upload(
            device,
            queue,
            &self.surfaces,
            wgpu::TextureFormat::Rgba8Unorm,
            mipmap::Kind::Surface,
        );
        let emissive = gpu::upload(
            device,
            queue,
            &self.emissives,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            mipmap::Kind::Emissive,
        );
        let faces = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("block-face-materials"),
            contents: bytemuck::cast_slice(&self.faces),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let models = model_vertices::buffer(device, self.faces.len());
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
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: models.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: poses.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&emissive),
                },
            ],
        })
    }
}

#[cfg(test)]
pub(crate) mod lod_edges;
