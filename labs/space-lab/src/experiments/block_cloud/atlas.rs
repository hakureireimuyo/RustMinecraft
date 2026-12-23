use glam::{Mat4, Vec3, Vec4};

use super::config::BlockCloudConfig;
use super::field::{ORTHO_HALF_D, ORTHO_HALF_H, ORTHO_HALF_W, PROTO_CAPTURE_CENTER_Y};
use super::mesh::{PrototypeMesh, build_prototype_library};
use super::pipeline::{
    VoxelUniform, create_color_texture, create_depth_view, create_voxel_pipeline,
};
use super::voxel::{CloudStats, PROTOTYPE_COUNT};
use crate::gpu::Gpu;

pub(super) const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(super) const CHORD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

pub(super) const ATLAS_AZIMUTH_VIEWS: u32 = 32;
pub(super) const ATLAS_ELEVATION_VIEWS: u32 = 7;
/// Pre-baked sky elevation angles (degrees) from above-cloud downward top-views (-14°)
/// through eye-level (0°) to below-cloud upward underside-views (+13°).
pub(super) const ATLAS_SKY_ELEVATION_DEGS: [f32; 7] = [-14.0, -8.5, -3.5, 0.0, 3.5, 7.5, 13.0];

pub(super) const TILE_WIDTH: u32 = 128;
pub(super) const TILE_HEIGHT: u32 = 64;
pub(super) const ATLAS_WIDTH: u32 = ATLAS_AZIMUTH_VIEWS * TILE_WIDTH; // 4096
pub(super) const ATLAS_HEIGHT: u32 = (PROTOTYPE_COUNT as u32) * ATLAS_ELEVATION_VIEWS * TILE_HEIGHT; // 2688

const UNIFORM_DYNAMIC_STRIDE: u64 = 256;

struct AtlasPrototypeSlice {
    first_index: u32,
    index_count: u32,
}

struct PrototypeLibraryGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    slices: Vec<AtlasPrototypeSlice>,
    stats: Vec<CloudStats>,
}

pub(super) struct AtlasGpu {
    bake_pipeline: wgpu::RenderPipeline,
    chord_pipeline: wgpu::RenderPipeline,
    bake_bind_group: wgpu::BindGroup,
    bake_uniforms: wgpu::Buffer,
    depth_view: wgpu::TextureView,
    pub geo_view: wgpu::TextureView,
    pub occ_view: wgpu::TextureView,
    pub chord_view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    prototypes: PrototypeLibraryGpu,
}

impl AtlasGpu {
    pub fn new(
        device: &wgpu::Device,
        voxel_shader: &wgpu::ShaderModule,
        config: &BlockCloudConfig,
    ) -> Result<Self, String> {
        let bake_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(
                        std::mem::size_of::<VoxelUniform>() as u64,
                    ),
                },
                count: None,
            }],
        });
        let total_tiles =
            (PROTOTYPE_COUNT as u64) * u64::from(ATLAS_AZIMUTH_VIEWS * ATLAS_ELEVATION_VIEWS);
        let bake_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-uniforms"),
            size: total_tiles * UNIFORM_DYNAMIC_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bake_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-bg"),
            layout: &bake_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &bake_uniforms,
                    offset: 0,
                    size: std::num::NonZeroU64::new(std::mem::size_of::<VoxelUniform>() as u64),
                }),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-pipeline-layout"),
            bind_group_layouts: &[Some(&bake_layout)],
            immediate_size: 0,
        });
        let bake_pipeline = create_voxel_pipeline(
            device,
            &pipeline_layout,
            voxel_shader,
            "fs_atlas_bake",
            &[
                Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
            ],
            Some(wgpu::Face::Back),
            true,
        );
        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let chord_pipeline = create_voxel_pipeline(
            device,
            &pipeline_layout,
            voxel_shader,
            "fs_chord_bake",
            &[Some(wgpu::ColorTargetState {
                format: CHORD_FORMAT,
                blend: Some(additive_blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            None,
            false,
        );

        let atlas_usages =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let geo_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-geo",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            atlas_usages,
        )
        .1;
        let occ_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-occ",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            atlas_usages,
        )
        .1;
        let chord_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-chord",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            CHORD_FORMAT,
            atlas_usages,
        )
        .1;
        let depth_view = create_depth_view(device, ATLAS_WIDTH, ATLAS_HEIGHT);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space-lab-block-cloud-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let proto_meshes = build_prototype_library(config.seed, config.erosion, config.archetype);
        let prototypes = upload_prototype_library(device, &proto_meshes)?;

        Ok(Self {
            bake_pipeline,
            chord_pipeline,
            bake_bind_group,
            bake_uniforms,
            depth_view,
            geo_view,
            occ_view,
            chord_view,
            sampler,
            prototypes,
        })
    }

    pub fn reload_prototypes(
        &mut self,
        device: &wgpu::Device,
        config: &BlockCloudConfig,
    ) -> Result<(), String> {
        let proto_meshes = build_prototype_library(config.seed, config.erosion, config.archetype);
        self.prototypes = upload_prototype_library(device, &proto_meshes)?;
        Ok(())
    }

    pub fn stats(&self) -> &[CloudStats] {
        &self.prototypes.stats
    }

    pub fn write_tile_uniforms(&self, gpu: &Gpu, config: &BlockCloudConfig) {
        let total_tiles =
            PROTOTYPE_COUNT * (ATLAS_AZIMUTH_VIEWS as usize) * (ATLAS_ELEVATION_VIEWS as usize);
        let mut raw = vec![0u8; total_tiles * (UNIFORM_DYNAMIC_STRIDE as usize)];
        let center = Vec3::new(0.0, PROTO_CAPTURE_CENTER_Y, 0.0);
        let mut tile_index = 0usize;

        for _proto in 0..PROTOTYPE_COUNT {
            for &sky_el_deg in &ATLAS_SKY_ELEVATION_DEGS {
                let (sin_el, cos_el) = sky_el_deg.to_radians().sin_cos();
                for az_idx in 0..ATLAS_AZIMUTH_VIEWS {
                    let phi =
                        (az_idx as f32) * std::f32::consts::TAU / (ATLAS_AZIMUTH_VIEWS as f32);
                    let to_eye =
                        Vec3::new(phi.sin() * cos_el, -sin_el, phi.cos() * cos_el).normalize();
                    let forward = -to_eye;
                    let right = forward.cross(Vec3::Y).normalize();
                    let up = right.cross(forward).normalize();
                    let vp = ortho_view_projection(
                        center,
                        right,
                        up,
                        forward,
                        ORTHO_HALF_W,
                        ORTHO_HALF_H,
                        ORTHO_HALF_D,
                    );

                    let uniform = VoxelUniform {
                        view_projection: vp.to_cols_array_2d(),
                        cam_right: right.extend(0.0).to_array(),
                        cam_up: up.extend(0.0).to_array(),
                        cam_to_eye: to_eye.extend(0.0).to_array(),
                        sun_and_warmth: [0.0, 1.0, 0.0, config.warmth],
                        controls: [config.haze, config.exposure, 0.0, 0.0],
                    };
                    let offset = tile_index * (UNIFORM_DYNAMIC_STRIDE as usize);
                    let bytes = bytemuck::bytes_of(&uniform);
                    raw[offset..offset + bytes.len()].copy_from_slice(bytes);
                    tile_index += 1;
                }
            }
        }
        gpu.queue.write_buffer(&self.bake_uniforms, 0, &raw);
    }

    pub fn encode_bake(&self, encoder: &mut wgpu::CommandEncoder) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space-lab-block-cloud-atlas-geo-pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.geo_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.occ_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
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
            pass.set_pipeline(&self.bake_pipeline);
            self.draw_all_tiles(&mut pass);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space-lab-block-cloud-atlas-chord-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.chord_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.chord_pipeline);
            self.draw_all_tiles(&mut pass);
        }
    }

    fn draw_all_tiles<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        pass.set_vertex_buffer(0, self.prototypes.vertices.slice(..));
        pass.set_index_buffer(self.prototypes.indices.slice(..), wgpu::IndexFormat::Uint32);
        let mut tile_index = 0u32;
        for (proto_idx, proto_slice) in self.prototypes.slices.iter().enumerate() {
            for el_idx in 0..ATLAS_ELEVATION_VIEWS {
                let row = (proto_idx as u32) * ATLAS_ELEVATION_VIEWS + el_idx;
                for az_idx in 0..ATLAS_AZIMUTH_VIEWS {
                    pass.set_viewport(
                        (az_idx * TILE_WIDTH) as f32,
                        (row * TILE_HEIGHT) as f32,
                        TILE_WIDTH as f32,
                        TILE_HEIGHT as f32,
                        0.0,
                        1.0,
                    );
                    let dyn_offset = tile_index * (UNIFORM_DYNAMIC_STRIDE as u32);
                    pass.set_bind_group(0, &self.bake_bind_group, &[dyn_offset]);
                    pass.draw_indexed(
                        proto_slice.first_index..proto_slice.first_index + proto_slice.index_count,
                        0,
                        0..1,
                    );
                    tile_index += 1;
                }
            }
        }
    }
}

pub(crate) fn ortho_view_projection(
    center: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    half_width: f32,
    half_height: f32,
    half_depth: f32,
) -> Mat4 {
    let row0 = Vec4::new(
        right.x / half_width,
        right.y / half_width,
        right.z / half_width,
        -center.dot(right) / half_width,
    );
    let row1 = Vec4::new(
        up.x / half_height,
        up.y / half_height,
        up.z / half_height,
        -center.dot(up) / half_height,
    );
    let inv_depth = 1.0 / (2.0 * half_depth);
    let row2 = Vec4::new(
        forward.x * inv_depth,
        forward.y * inv_depth,
        forward.z * inv_depth,
        (-center.dot(forward) + half_depth) * inv_depth,
    );
    let row3 = Vec4::new(0.0, 0.0, 0.0, 1.0);
    Mat4::from_cols(row0, row1, row2, row3).transpose()
}

fn upload_prototype_library(
    device: &wgpu::Device,
    prototypes: &[PrototypeMesh],
) -> Result<PrototypeLibraryGpu, String> {
    use wgpu::util::DeviceExt;
    let mut all_vertices = Vec::new();
    let mut all_indices = Vec::new();
    let mut slices = Vec::with_capacity(prototypes.len());
    let mut stats = Vec::with_capacity(prototypes.len());

    for proto in prototypes {
        let base_vertex = u32::try_from(all_vertices.len())
            .map_err(|_| "原型图集顶点数超出 u32 范围".to_string())?;
        let first_index = u32::try_from(all_indices.len())
            .map_err(|_| "原型图集索引偏移超出 u32 范围".to_string())?;
        let index_count = u32::try_from(proto.indices.len())
            .map_err(|_| "原型图集索引数超出 u32 范围".to_string())?;
        all_vertices.extend_from_slice(&proto.vertices);
        all_indices.extend(proto.indices.iter().map(|&idx| base_vertex + idx));
        slices.push(AtlasPrototypeSlice {
            first_index,
            index_count,
        });
        stats.push(proto.stats);
    }

    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-proto-vertices"),
        contents: bytemuck::cast_slice(&all_vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-proto-indices"),
        contents: bytemuck::cast_slice(&all_indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    Ok(PrototypeLibraryGpu {
        vertices,
        indices,
        slices,
        stats,
    })
}
