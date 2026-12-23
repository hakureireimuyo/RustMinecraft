use super::atlas::{ATLAS_AZIMUTH_VIEWS, ATLAS_SKY_ELEVATION_DEGS, AtlasGpu};
use super::config::BlockCloudConfig;
use super::field::{BandQuadInstance, WorldCloudInstance, project_field_to_band_quads};
use super::pipeline::{
    DistantSkyUniform, QUAD_INSTANCE_ATTRIBUTES, create_color_texture, sampler_entry,
    texture_entry, uniform_entry,
};
use crate::gpu::Gpu;

const BAND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const TARGET_BAND_WIDTH: u32 = 6144;
pub(super) const BAND_HEIGHT: u32 = 256;
const INITIAL_QUAD_CAPACITY: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub(super) struct BandState {
    pub player_y: f32,
    pub wind_x_m: f32,
    pub sun_az: f32,
    pub sun_el: f32,
    pub window_deg: [f32; 2],
    pub quad_count: u32,
}

pub(super) struct HorizonBandGpu {
    pub width: u32,
    splat_pipeline: wgpu::RenderPipeline,
    bake_bind_group: wgpu::BindGroup,
    bake_uniform: wgpu::Buffer,
    quad_buffer: wgpu::Buffer,
    quad_capacity: usize,
    views: [wgpu::TextureView; 2],
    pub sampler: wgpu::Sampler,
    display_idx: usize,
    build_idx: usize,
    pub display_state: BandState,
    pub building_state: BandState,
    pub next_slice: u32,
}

impl HorizonBandGpu {
    pub fn new(
        device: &wgpu::Device,
        distant_shader: &wgpu::ShaderModule,
        atlas: &AtlasGpu,
        field_len: usize,
        config: &BlockCloudConfig,
    ) -> Self {
        let max_dim = device.limits().max_texture_dimension_2d;
        let width = (max_dim.min(TARGET_BAND_WIDTH) / 64).max(1) * 64;
        let usages = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view0 = create_color_texture(
            device,
            "space-lab-block-cloud-band-0",
            width,
            BAND_HEIGHT,
            BAND_FORMAT,
            usages,
        )
        .1;
        let view1 = create_color_texture(
            device,
            "space-lab-block-cloud-band-1",
            width,
            BAND_HEIGHT,
            BAND_FORMAT,
            usages,
        )
        .1;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space-lab-block-cloud-band-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bake_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-band-bake-layout"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                sampler_entry(4),
            ],
        });
        let bake_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-band-bake-uniform"),
            size: std::mem::size_of::<DistantSkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bake_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-band-bake-bg"),
            layout: &bake_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: bake_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas.geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&atlas.occ_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&atlas.chord_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&atlas.sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-band-bake-pipeline-layout"),
            bind_group_layouts: &[Some(&bake_layout)],
            immediate_size: 0,
        });
        let splat_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-block-cloud-band-splat-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: distant_shader,
                entry_point: Some("vs_band_splat"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<BandQuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD_INSTANCE_ATTRIBUTES,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: distant_shader,
                entry_point: Some("fs_band_splat"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: BAND_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let quad_capacity = INITIAL_QUAD_CAPACITY.max(field_len + 256);
        let quad_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-band-quads"),
            size: (quad_capacity * std::mem::size_of::<BandQuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let dummy_state = BandState {
            player_y: config.player_y,
            wind_x_m: 0.0,
            sun_az: config.sun_azimuth,
            sun_el: config.sun_elevation,
            window_deg: [0.5, 14.0],
            quad_count: 0,
        };

        Self {
            width,
            splat_pipeline,
            bake_bind_group,
            bake_uniform,
            quad_buffer,
            quad_capacity,
            views: [view0, view1],
            sampler,
            display_idx: 0,
            build_idx: 1,
            display_state: dummy_state,
            building_state: dummy_state,
            next_slice: 0,
        }
    }

    pub fn display_view(&self) -> &wgpu::TextureView {
        &self.views[self.display_idx]
    }

    pub fn prepare_quads(
        &mut self,
        gpu: &Gpu,
        field: &[WorldCloudInstance],
        config: &BlockCloudConfig,
        wind_x_m: f32,
    ) -> BandState {
        let (window_deg, quads) = project_field_to_band_quads(
            field,
            config.player_y,
            wind_x_m,
            config.layer.mask(),
            &ATLAS_SKY_ELEVATION_DEGS,
            ATLAS_AZIMUTH_VIEWS,
        );
        if quads.len() > self.quad_capacity {
            self.quad_capacity = quads.len().next_power_of_two();
            self.quad_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("space-lab-block-cloud-band-quads"),
                size: (self.quad_capacity * std::mem::size_of::<BandQuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !quads.is_empty() {
            gpu.queue
                .write_buffer(&self.quad_buffer, 0, bytemuck::cast_slice(&quads));
        }
        BandState {
            player_y: config.player_y,
            wind_x_m,
            sun_az: config.sun_azimuth,
            sun_el: config.sun_elevation,
            window_deg,
            quad_count: quads.len() as u32,
        }
    }

    pub fn write_bake_uniform(&self, gpu: &Gpu, uniform: &DistantSkyUniform) {
        gpu.queue
            .write_buffer(&self.bake_uniform, 0, bytemuck::bytes_of(uniform));
    }

    pub fn encode_display_all_slices(&self, encoder: &mut wgpu::CommandEncoder, total_slices: u32) {
        let slices = total_slices.max(1);
        for slice in 0..slices {
            self.encode_slice(
                encoder,
                &self.views[self.display_idx],
                slice,
                slices,
                self.display_state.quad_count,
            );
        }
    }

    /// Encodes one time-sliced sector into the background `building` buffer and returns `true`
    /// when all sectors have finished and `display`/`building` have been atomically swapped.
    pub fn step_background_slice(&mut self, gpu: &Gpu, total_slices: u32) -> bool {
        let slices = total_slices.max(1);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("space-lab-block-cloud-slice-update-encoder"),
            });
        self.encode_slice(
            &mut encoder,
            &self.views[self.build_idx],
            self.next_slice,
            slices,
            self.building_state.quad_count,
        );
        gpu.queue.submit(std::iter::once(encoder.finish()));

        self.next_slice += 1;
        if self.next_slice >= slices {
            std::mem::swap(&mut self.display_idx, &mut self.build_idx);
            self.display_state = self.building_state;
            self.next_slice = 0;
            true
        } else {
            false
        }
    }

    fn encode_slice(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        slice: u32,
        total_slices: u32,
        quad_count: u32,
    ) {
        let total = total_slices.max(1);
        let x0 = (slice * self.width) / total;
        let x1 = ((slice + 1) * self.width) / total;
        if x1 <= x0 {
            return;
        }
        let load = if slice == 0 {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-block-cloud-band-splat-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(0.0, 0.0, self.width as f32, BAND_HEIGHT as f32, 0.0, 1.0);
        pass.set_scissor_rect(x0, 0, x1 - x0, BAND_HEIGHT);
        if quad_count > 0 {
            pass.set_pipeline(&self.splat_pipeline);
            pass.set_bind_group(0, &self.bake_bind_group, &[]);
            pass.set_vertex_buffer(0, self.quad_buffer.slice(..));
            pass.draw(0..6, 0..quad_count);
        }
    }
}
