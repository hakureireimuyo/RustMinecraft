mod atlas;
mod band;
pub mod config;
pub mod field;
pub mod mesh;
mod pipeline;
pub mod voxel;

pub use config::{BlockCloudConfig, DESCRIPTION, HELP, Layer, NAME, ViewMode};

use atlas::{ATLAS_AZIMUTH_VIEWS, ATLAS_ELEVATION_VIEWS, ATLAS_HEIGHT, ATLAS_WIDTH, AtlasGpu};
use band::{BAND_HEIGHT, BandState, HorizonBandGpu};
use config::default_camera_for;
use field::{
    CLOUD_BASE_WORLD_Y, MAX_FIELD_DIST_M, MIN_FIELD_DIST_M, WorldCloudInstance,
    build_distant_cloud_field,
};
use pipeline::{
    DistantSkyUniform, NearRendererGpu, create_fullscreen_pipeline, random_seed, sampler_entry,
    seed_uniforms, texture_entry, uniform_entry, wrap_deg_180,
};
use voxel::{BY, ENV_DEPTH, ENV_HEIGHT, ENV_WIDTH, PROTOTYPE_COUNT};

use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};

pub struct BlockCloudSpace {
    config: BlockCloudConfig,
    target_format: wgpu::TextureFormat,
    camera: OrbitCamera,

    near: NearRendererGpu,
    atlas: AtlasGpu,
    band: HorizonBandGpu,
    cloud_field: Vec<WorldCloudInstance>,
    needs_seed_rebuild: bool,

    sky_layout: wgpu::BindGroupLayout,
    sky_pipeline: wgpu::RenderPipeline,
    atlas_inspect_pipeline: wgpu::RenderPipeline,
    sky_uniform: wgpu::Buffer,
    sky_bind_group: wgpu::BindGroup,

    seed_vec: [f32; 4],
}

impl BlockCloudSpace {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
        config: &BlockCloudConfig,
    ) -> Result<Self, String> {
        let device = &gpu.device;
        let voxel_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-block-cloud-voxel-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("block_cloud.wgsl").into()),
        });
        let distant_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-block-cloud-distant-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("distant_sky.wgsl").into()),
        });

        let near = NearRendererGpu::new(
            device,
            &voxel_shader,
            format,
            common.width,
            common.height,
            config,
        )?;
        let atlas = AtlasGpu::new(device, &voxel_shader, config)?;
        let cloud_field = build_distant_cloud_field(config.seed);
        let band = HorizonBandGpu::new(device, &distant_shader, &atlas, cloud_field.len(), config);

        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-sky-layout"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                sampler_entry(4),
                texture_entry(5),
                sampler_entry(6),
            ],
        });
        let sky_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-sky-uniform"),
            size: std::mem::size_of::<DistantSkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-sky-pipeline-layout"),
            bind_group_layouts: &[Some(&sky_layout)],
            immediate_size: 0,
        });
        let sky_pipeline = create_fullscreen_pipeline(
            device,
            &sky_pipeline_layout,
            &distant_shader,
            "fs_sky",
            format,
        );
        let atlas_inspect_pipeline = create_fullscreen_pipeline(
            device,
            &sky_pipeline_layout,
            &distant_shader,
            "fs_atlas_inspect",
            format,
        );
        let sky_bind_group =
            create_sky_bind_group(device, &sky_layout, &sky_uniform, &atlas, &band);

        let camera = default_camera_for(config, band.display_state.window_deg);
        let mut space = Self {
            config: config.clone(),
            target_format: format,
            camera,
            near,
            atlas,
            band,
            cloud_field,
            needs_seed_rebuild: false,
            sky_layout,
            sky_pipeline,
            atlas_inspect_pipeline,
            sky_uniform,
            sky_bind_group,
            seed_vec: seed_uniforms(config.seed),
        };
        space.bake_atlas_and_initial_band(gpu);
        space.camera = default_camera_for(config, space.band.display_state.window_deg);
        log::info!("{}", space.summary());
        Ok(space)
    }

    fn rebuild_sky_bind_group(&mut self, device: &wgpu::Device) {
        self.sky_bind_group = create_sky_bind_group(
            device,
            &self.sky_layout,
            &self.sky_uniform,
            &self.atlas,
            &self.band,
        );
    }

    fn distant_uniform(
        &self,
        camera: OrbitCamera,
        aspect: f32,
        state: BandState,
    ) -> DistantSkyUniform {
        let (forward, right, up) = camera.basis();
        let vis = self.config.layer.visibility();
        DistantSkyUniform {
            forward: forward.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            view: [
                (camera.fov_y.to_radians() * 0.5).tan(),
                aspect,
                state.player_y,
                state.wind_x_m,
            ],
            light: [
                state.sun_az.to_radians(),
                state.sun_el.to_radians(),
                self.config.warmth,
                self.config.exposure,
            ],
            layers: [self.config.haze, vis[0], vis[1], vis[2]],
            seed: self.seed_vec,
            metrics: [
                self.band.width as f32,
                BAND_HEIGHT as f32,
                PROTOTYPE_COUNT as f32,
                ATLAS_AZIMUTH_VIEWS as f32,
            ],
            projection: [
                state.window_deg[0],
                state.window_deg[1],
                CLOUD_BASE_WORLD_Y,
                state.quad_count as f32,
            ],
        }
    }

    fn bake_atlas_and_initial_band(&mut self, gpu: &Gpu) {
        self.atlas.write_tile_uniforms(gpu, &self.config);
        let initial_state = self
            .band
            .prepare_quads(gpu, &self.cloud_field, &self.config, 0.0);
        self.band.display_state = initial_state;
        self.band.building_state = initial_state;

        let bake_uniform = self.distant_uniform(self.camera, 16.0 / 9.0, initial_state);
        self.band.write_bake_uniform(gpu, &bake_uniform);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("space-lab-block-cloud-prebake-encoder"),
            });
        self.atlas.encode_bake(&mut encoder);
        self.band
            .encode_display_all_slices(&mut encoder, self.config.slices);
        gpu.queue.submit(std::iter::once(encoder.finish()));

        self.band.next_slice = 0;
        self.needs_seed_rebuild = false;
        self.rebuild_sky_bind_group(&gpu.device);
    }

    fn regenerate_seed(&mut self, gpu: &Gpu, new_seed: u32) -> Result<(), String> {
        self.config.seed = new_seed;
        self.seed_vec = seed_uniforms(new_seed);
        self.near.reload_mesh(&gpu.device, &self.config)?;
        self.atlas.reload_prototypes(&gpu.device, &self.config)?;
        self.cloud_field = build_distant_cloud_field(self.config.seed);
        self.bake_atlas_and_initial_band(gpu);
        Ok(())
    }

    fn render_fullscreen_pass(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        label: &'static str,
        frame: &SpaceFrame,
    ) {
        let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
        let uniform = self.distant_uniform(frame.camera, aspect, self.band.display_state);
        gpu.queue
            .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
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
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.sky_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Space for BlockCloudSpace {
    fn camera(&self) -> OrbitCamera {
        self.camera
    }

    fn camera_mut(&mut self) -> &mut OrbitCamera {
        &mut self.camera
    }

    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.near.resize(&gpu.device, width, height);
    }

    fn zoom(&mut self, scroll: f64) {
        match self.config.mode {
            ViewMode::Sky => {
                self.camera.fov_y =
                    (self.camera.fov_y * ((-scroll * 0.0018) as f32).exp()).clamp(10.0, 110.0);
            }
            ViewMode::Near | ViewMode::Atlas => self.camera.zoom(scroll),
        }
    }

    fn extra_controls(&self) -> &'static str {
        " | W/S or Up/Down player-y | M mode | N seed | [ ] sun"
    }

    fn key_pressed(&mut self, key: winit::keyboard::KeyCode) -> bool {
        match key {
            winit::keyboard::KeyCode::KeyM => {
                self.config.mode = self.config.mode.next();
                self.camera = default_camera_for(&self.config, self.band.display_state.window_deg);
                true
            }
            winit::keyboard::KeyCode::KeyW | winit::keyboard::KeyCode::ArrowUp => {
                self.config.player_y = (self.config.player_y + 180.0).clamp(-500.0, 4_000.0);
                self.band.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::KeyS | winit::keyboard::KeyCode::ArrowDown => {
                self.config.player_y = (self.config.player_y - 180.0).clamp(-500.0, 4_000.0);
                self.band.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::BracketLeft => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth - 15.0);
                self.band.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::BracketRight => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth + 15.0);
                self.band.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::KeyN => {
                self.config.seed = random_seed();
                self.seed_vec = seed_uniforms(self.config.seed);
                self.needs_seed_rebuild = true;
                true
            }
            _ => false,
        }
    }

    fn update(&mut self, gpu: &Gpu, frame: &SpaceFrame) {
        if self.needs_seed_rebuild {
            let _ = self.regenerate_seed(gpu, self.config.seed);
        }
        if self.config.mode != ViewMode::Sky || frame.elapsed_seconds <= 0.0 {
            return;
        }

        if self.band.next_slice == 0 {
            let wind_x_m = frame.elapsed_seconds * 28.0;
            self.band.building_state =
                self.band
                    .prepare_quads(gpu, &self.cloud_field, &self.config, wind_x_m);
        }

        let bake_uniform = self.distant_uniform(frame.camera, 16.0 / 9.0, self.band.building_state);
        self.band.write_bake_uniform(gpu, &bake_uniform);

        if self.band.step_background_slice(gpu, self.config.slices) {
            self.rebuild_sky_bind_group(&gpu.device);
        }
    }

    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String> {
        match self.config.mode {
            ViewMode::Near => {
                let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
                self.near
                    .render(gpu, encoder, target, frame.camera, aspect, &self.config);
            }
            ViewMode::Sky => {
                self.render_fullscreen_pass(
                    gpu,
                    encoder,
                    target,
                    &self.sky_pipeline,
                    "space-lab-block-cloud-sky-pass",
                    frame,
                );
            }
            ViewMode::Atlas => {
                self.render_fullscreen_pass(
                    gpu,
                    encoder,
                    target,
                    &self.atlas_inspect_pipeline,
                    "space-lab-block-cloud-atlas-inspect-pass",
                    frame,
                );
            }
        }
        Ok(())
    }

    fn summary(&self) -> String {
        let stats_source = if self.config.mode == ViewMode::Near {
            self.near.stats()
        } else {
            self.atlas.stats()
        };
        let clouds_summary: Vec<String> = stats_source
            .iter()
            .enumerate()
            .map(|(index, stats)| {
                format!(
                    "{}({}):blocks={},boxes={},layers={},faces={},culled={},top={:.1}",
                    index,
                    stats.archetype.name(),
                    stats.coarse_blocks,
                    stats.merged_boxes,
                    stats.active_layers,
                    stats.faces,
                    stats.culled_interior_faces,
                    stats.top_height
                )
            })
            .collect();
        format!(
            "experiment=block-cloud hypothesis=painter_splat_xz_cloudscape mode={} player_y={:.1} cloud_y={:.1} archetype={} layer={} slices={} crossfade=off seed={} erosion={:.3} field_instances={} splat_quads={} depth_km={:.1}..{:.1} envelope={:.0}x{:.0}x{:.0}(layers={}) atlas={}x{}({}x{}xz_x{}el) band={}x{}({:.2}..{:.2}deg) sun_azimuth={:.1} sun_elevation={:.1} haze={:.3} warmth={:.3} exposure={:.3} prototypes=[{}] target_format={:?} yaw={:.1} pitch={:.1} distance={:.1} fov={:.1}",
            self.config.mode.name(),
            self.config.player_y,
            CLOUD_BASE_WORLD_Y,
            self.config.archetype.name(),
            self.config.layer.name(),
            self.config.slices,
            self.config.seed,
            self.config.erosion,
            self.cloud_field.len(),
            self.band.display_state.quad_count,
            MIN_FIELD_DIST_M * 0.001,
            MAX_FIELD_DIST_M * 0.001,
            ENV_WIDTH,
            ENV_HEIGHT,
            ENV_DEPTH,
            BY,
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            PROTOTYPE_COUNT,
            ATLAS_AZIMUTH_VIEWS,
            ATLAS_ELEVATION_VIEWS,
            self.band.width,
            BAND_HEIGHT,
            self.band.display_state.window_deg[0],
            self.band.display_state.window_deg[1],
            self.config.sun_azimuth,
            self.config.sun_elevation,
            self.config.haze,
            self.config.warmth,
            self.config.exposure,
            clouds_summary.join(";"),
            self.target_format,
            self.camera.yaw,
            self.camera.pitch,
            self.camera.distance,
            self.camera.fov_y,
        )
    }
}

fn create_sky_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    atlas: &AtlasGpu,
    band: &HorizonBandGpu,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("space-lab-block-cloud-sky-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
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
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(band.display_view()),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(&band.sampler),
            },
        ],
    })
}

#[cfg(test)]
mod tests;
