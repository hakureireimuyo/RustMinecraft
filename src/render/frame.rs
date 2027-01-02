use std::time::Instant;

use glam::{IVec3, Mat4, Vec3};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::frustum::Frustum;
use crate::render::uniforms::Globals;
use crate::render_mode::RenderMode;
use crate::ui::menu;

use super::mesh::SharedMesh;
use super::{RenderStats, Renderer, VegetationDraw, hiz, shadow, sky, timing};

/// 当前观察帧的矩阵与整数锚点基准；实时帧的剔除只使用这一相机。
/// F4 快照帧仍从这里取观察矩阵，但绘制集合固定来自 [`SubmittedSet`]。
#[derive(Clone, Copy)]
struct ViewBasis {
    anchor: IVec3,
    anchor_f: Vec3,
    local_eye: Vec3,
    world_eye: Vec3,
    view_proj: Mat4,
}

impl ViewBasis {
    fn new(camera: &Camera, aspect: f32) -> Self {
        let anchor = camera.anchor();
        let anchor_f = anchor.as_vec3();
        Self {
            anchor,
            anchor_f,
            local_eye: camera.position - anchor_f,
            world_eye: camera.position,
            view_proj: camera.view_proj_relative(anchor, aspect),
        }
    }
}

/// 一个实时帧真正提交给 GPU 的冻结副本。F4 只读取这份副本，
/// 不再运行该帧的视锥、Hi-Z、背面或植被剔除。
#[derive(Clone)]
pub(super) struct SubmittedSet {
    pub(super) ready: bool,
    source_camera: Camera,
    opaque: Vec<DrawRun>,
    water: Vec<DrawRun>,
    vegetation: Vec<VegetationDraw>,
    culled: usize,
    far_tiles: usize,
    occluded_cells: usize,
    in_view_cells: usize,
}

impl Default for SubmittedSet {
    fn default() -> Self {
        Self {
            ready: false,
            source_camera: Camera::default(),
            opaque: Vec::new(),
            water: Vec::new(),
            vegetation: Vec::new(),
            culled: 0,
            far_tiles: 0,
            occluded_cells: 0,
            in_view_cells: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct DrawRun {
    /// 0 近景聚簇池，1 远景瓦片池；不同池的页号互不相关。
    pool: u8,
    /// 同一 pass 内预留的管线批次键。
    pipeline: u8,
    /// 单图集地形目前只有一个材质批次；预留给后续植被/多材质管线。
    material: u16,
    mesh: SharedMesh,
    start: u32,
    count: u32,
    instance: u32,
}

impl DrawRun {
    fn sort_key(&self) -> (u8, u16, u8, u32, u32, u64) {
        (
            self.pipeline,
            self.material,
            self.pool,
            self.mesh.vertex.page,
            self.mesh.index.page,
            self.mesh.index.offset,
        )
    }
}

impl Renderer {
    fn draw_runs(&self, pass: &mut wgpu::RenderPass<'_>, draw_list: &[DrawRun]) -> usize {
        let mut bound: Option<(u8, u32, u32)> = None;
        let mut page_binds = 0usize;
        for run in draw_list {
            if run.count == 0 {
                continue;
            }
            let pages = (run.pool, run.mesh.vertex.page, run.mesh.index.page);
            let pool = if run.pool == 0 {
                &self.cluster_pool
            } else {
                &self.tile_pool
            };
            if bound != Some(pages) {
                pool.bind_pages(pass, run.mesh.vertex.page, run.mesh.index.page);
                bound = Some(pages);
                page_binds += 1;
            }
            pool.draw_range_on_pages(pass, &run.mesh, run.start, run.count, run.instance);
        }
        page_binds
    }

    fn draw_shadow_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        enhanced: &super::EnhancedLighting,
        cascade: usize,
        matrix: Mat4,
        anchor: IVec3,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let light_frustum = Frustum::from_view_proj(matrix);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun-shadow-pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &enhanced.shadow_views[cascade],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.shadow_pipeline);
        pass.set_bind_group(0, &self.globals_bind_group, &[]);
        pass.set_bind_group(1, &self.atlas_bind_group, &[]);
        pass.set_bind_group(2, &self.origin_bind_group, &[]);
        pass.set_bind_group(3, &enhanced.cascade_bind_groups[cascade], &[]);
        let mut runs = Vec::new();
        for cluster in self
            .clusters
            .values()
            .flatten()
            .chain(self.retired.values())
        {
            // 投影物可能在相机视锥之外，只按太阳视锥剔除。
            let offset = cluster.relative_offset([anchor.x, anchor.y, anchor.z]);
            if light_frustum.intersects_aabb(offset + cluster.min_local, offset + cluster.max_local)
            {
                runs.push(DrawRun {
                    pool: 0,
                    pipeline: 1,
                    material: 0,
                    mesh: cluster.mesh,
                    start: 0,
                    count: cluster.mesh.opaque_count + cluster.mesh.translucent_count,
                    instance: cluster.origin_slot,
                });
            }
        }
        for (key, shadow) in &self.tile_shadows {
            let tile = &self.tile_meshes[key];
            let offset = tile.relative_offset([anchor.x, anchor.y, anchor.z]);
            if shadow.mesh.index_count > 0
                && light_frustum
                    .intersects_aabb(offset + shadow.min_local, offset + shadow.max_local)
            {
                runs.push(DrawRun {
                    pool: 1,
                    pipeline: 1,
                    material: 0,
                    mesh: shadow.mesh,
                    start: 0,
                    count: shadow.mesh.index_count,
                    instance: tile.origin_slot,
                });
            }
        }
        runs.sort_unstable_by_key(DrawRun::sort_key);
        self.draw_runs(&mut pass, &runs);
    }

    /// 只有本帧确实提交到离屏目标或交换链时才返回 true。
    pub fn render(
        &mut self,
        gpu: &mut GpuContext,
        camera: &Camera,
        ui: crate::ui::UiFrame<'_>,
    ) -> bool {
        let snapshot = self.snapshot.clone();
        let frozen = snapshot.is_some();
        let pending_snapshot = self.snapshot_pending && !frozen;
        let freeze_time = frozen || pending_snapshot;
        self.cluster_frame = self.cluster_frame.wrapping_add(1);
        // 快照可能仍引用上一实时帧正在退休的聚簇；冻结期间绝不能回收这些页。
        if !frozen {
            self.cluster_pool.reclaim(self.cluster_frame);
        }
        self.prepare_origin_buffer(gpu);
        self.model_poses.upload(&gpu.queue);
        // 渲染坐标统一减去相机整数锚点，相机跨大坐标时矩阵与顶点仍保持小数精度。
        let ViewBasis {
            anchor,
            anchor_f,
            local_eye: camera_eye,
            world_eye,
            view_proj,
        } = ViewBasis::new(camera, gpu.aspect_ratio());
        // 水面和植被用连续时间；天空、天气与云只用分钟步进的视觉时间。
        let animation_time = self.clock.now();
        let visual_time = self
            .clock
            .visual_elapsed()
            .rem_euclid(super::DAY_CYCLE_SECONDS);
        let time_seconds = if freeze_time {
            *self.held_time.get_or_insert(animation_time)
        } else {
            self.held_time = None;
            visual_time
        };
        let animation_time = if freeze_time {
            time_seconds
        } else {
            animation_time
        };
        let sun = shadow::sun_direction(time_seconds);
        let atmosphere = sky::Atmosphere::from_sun(sun);
        let daylight = atmosphere.daylight;
        let weather = &self.weather;
        let sun_intensity = atmosphere.sun_intensity * (1.0 - weather.overcast);
        // 直射光已经落到地平线以下时不必再画阴影贴图。
        let shadows = self.settings.shadows
            && self.settings.mode == RenderMode::Textured
            && sun_intensity > 0.02;
        if let Some(enhanced) = &mut self.enhanced {
            enhanced.local_lights.upload(
                &gpu.queue,
                &enhanced.light_buffer,
                &enhanced.visibility_buffer,
            );
        }
        let mut has_glass = false;
        if shadows && let Some(enhanced) = &mut self.enhanced {
            enhanced.glass.upload(&gpu.queue, &enhanced.glass_buffer);
            has_glass = enhanced.glass.active();
        }
        let shadow_sun = if shadows {
            shadow::sun_direction((time_seconds * 2.0).floor() * 0.5)
        } else {
            sun
        };
        let light_eye = snapshot
            .as_ref()
            .map_or(world_eye, |set| set.source_camera.position);
        let projection = shadow::Projection::new(shadow_sun, crate::units::MAX_WORLD_HEIGHT);
        let cascades =
            shadow::RADII.map(|radius| shadows.then(|| projection.cascade(light_eye, radius)));
        let shadow_matrices = cascades.map(|c| c.map_or(Mat4::IDENTITY, |c| c.matrix(anchor_f)));
        let (width, height) = gpu.size();
        // S5 远景瓦片启用后，雾延伸到新的粗覆盖半径，避免远瓦片被近景雾完全吞掉。
        let (fog_start, fog_end) = if self.tile_far_radius > self.layout.extent_blocks() {
            (
                (self.tile_far_radius * 0.5).max(self.layout.fog_blocks().0),
                self.tile_far_radius * 0.95,
            )
        } else {
            self.layout.fog_blocks()
        };
        let aerial = self.aerial_perspective();
        let visibility = aerial.map_or(f32::INFINITY, |value| value.visibility);
        let fog_end = fog_end.min(visibility);
        let fog_start = fog_start.min(fog_end * 0.8);
        let fog_coverage = aerial.map_or(0.0, |value| value.coverage);
        let horizon_fade = aerial.map_or(0.0, |value| value.horizon_fade);
        let camera_local = camera.position - anchor_f;
        // 雾带随低地抬升，山峰上方仍保持开阔。
        let valley_level = self.environment.elevation.clamp(100.0, 280.0) as i32;
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos_far: camera_local.extend(camera.zfar).to_array(),
            camera_anchor: [anchor.x, anchor.y, anchor.z, valley_level],
            snapshot_face_camera: snapshot.as_ref().map_or([0.0; 4], |set| {
                (set.source_camera.position - anchor_f)
                    .extend(1.0)
                    .to_array()
            }),
            weather: [
                weather.ground,
                horizon_fade,
                weather.overcast,
                if self.show_clouds {
                    weather.cloud_cover
                } else {
                    0.0
                },
            ],
            sky_light: atmosphere
                .ambient
                .extend(atmosphere.ambient_scale)
                .to_array(),
            sun_light: atmosphere.sun_color.extend(sun_intensity).to_array(),
            horizon_color: atmosphere.horizon.extend(1.0).to_array(),
            zenith_color: atmosphere.zenith.extend(1.0).to_array(),
            light_view_proj: shadow_matrices.map(|matrix| matrix.to_cols_array_2d()),
            sun: sun.extend(if shadows { 1.0 } else { 0.0 }).to_array(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            sky_params: [width as f32, height as f32, animation_time, daylight],
            sky_phase: [
                atmosphere.night,
                atmosphere.twilight,
                time_seconds / super::DAY_CYCLE_SECONDS,
                weather.rain,
            ],
            fog: [fog_start, fog_end, 4.0 / visibility, fog_coverage],
            shadow_splits: shadow::RADII,
            material_flags: [
                self.settings.parallax as u32,
                self.settings.surface_shading as u32,
                self.settings.enhanced_lighting as u32,
                has_glass as u32,
            ],
            terrain_seed: [self.terrain_seed, 0, 0, 0],
            shadow_depth: projection.depth_ranges(),
            shadow_texel: shadow::world_texels(),
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        self.post
            .rebuild(&gpu.device, &gpu.queue, gpu.size(), &self.depth_view);

        let (view, frame) = if let Some(target) = &self.capture {
            (target.view.clone(), None)
        } else {
            let surface = gpu
                .surface
                .as_ref()
                .expect("窗口渲染缺少 surface（离屏渲染应启用 capture 目标）");
            let acquire = crate::runtime_log::ACQUIRE.start();
            let texture = surface.get_current_texture();
            drop(acquire);
            let frame = match texture {
                wgpu::CurrentSurfaceTexture::Success(frame)
                | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                wgpu::CurrentSurfaceTexture::Outdated => {
                    crate::runtime_log::OUTDATED.hit();
                    gpu.reconfigure();
                    return false;
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    log::warn!("surface lost");
                    gpu.reconfigure();
                    return false;
                }
                wgpu::CurrentSurfaceTexture::Timeout => {
                    crate::runtime_log::TIMEOUT.hit();
                    return false;
                }
                wgpu::CurrentSurfaceTexture::Occluded => {
                    crate::runtime_log::OCCLUDED.hit();
                    return false;
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    log::error!("surface validation error");
                    return false;
                }
            };
            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            (view, Some(frame))
        };

        let culling_frustum = Frustum::from_view_proj(view_proj);
        // 以包围盒最近点判定，跨越雾边界的网格仍完整提交。
        let visible = |min: glam::Vec3, max: glam::Vec3| {
            culling_frustum.intersects_aabb(min, max)
                && (self.enhanced.is_none()
                    || self.settings.mode != RenderMode::Textured
                    || camera_eye.distance_squared(camera_eye.clamp(min, max)) <= fog_end * fog_end)
        };

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        let mut drawn = 0usize;
        let mut far_tiles = 0usize;
        let mut culled = 0usize;
        let mut occluded_cells = 0usize;
        let mut in_view_cells = 0usize;
        let cull_ms: f32;
        let mut triangles = 0usize;
        let mut draws = 0usize;
        let binds: usize;
        let geometry_generation = self.geometry_generation;
        let (hidden, capture, hiz_ms, displacement) = if frozen {
            (
                None,
                false,
                self.hiz.as_ref().map_or(0.0, hiz::HiZ::last_ms),
                0.0,
            )
        } else {
            let ready = self.hiz.as_mut().is_some_and(|h| h.prepare(Instant::now()));
            let hidden = self
                .hiz
                .as_ref()
                .map(hiz::HiZ::hidden)
                .filter(|ready| ready.matches(camera, gpu.size(), geometry_generation));
            let hiz_ms = self.hiz.as_ref().map_or(0.0, hiz::HiZ::last_ms);
            let displacement = hidden.map_or(0.0, |s| s.displacement_squared(world_eye));
            (hidden, ready, hiz_ms, displacement)
        };
        let mut candidates = Vec::new();

        // 只有上一帧的时间戳已经读回来，才录制新的一帧，避免覆盖暂存缓冲。
        let timers = self.timers.as_ref();
        let record_gpu = timers.is_some_and(timing::Timers::idle);
        let mut stamp_mask = 0u16;

        if shadows && let Some(enhanced) = &self.enhanced {
            let mut dirty = (0..shadow::CASCADES)
                .filter(|&i| self.shadow_cache[i] != cascades[i])
                .peekable();
            let mut first = true;
            while let Some(index) = dirty.next() {
                let matrix = shadow_matrices[index];
                gpu.queue.write_buffer(
                    &enhanced.cascade_buffers[index],
                    0,
                    bytemuck::bytes_of(&shadow::CascadeUniform {
                        view_proj: matrix.to_cols_array_2d(),
                    }),
                );
                // One timestamp interval covers all dirty cascades, including skipped layers.
                let last = dirty.peek().is_none();
                let writes = timers.filter(|_| record_gpu).and_then(|timer| {
                    let span = timing::Span::Shadow;
                    stamp_mask |= span.bit();
                    match (first, last) {
                        (true, true) => Some(timer.render_writes(span)),
                        (true, false) => Some(timer.begin_writes(span)),
                        (false, true) => Some(timer.end_writes(span)),
                        _ => None,
                    }
                });
                first = false;
                self.draw_shadow_map(&mut encoder, enhanced, index, matrix, anchor, writes);
            }
            self.shadow_cache = cascades;
        }

        let mut next_live_submission = None;
        let scene_view = self.post.scene_view();
        {
            let cull_start = Instant::now();
            let mut draw_list;
            let water_runs;
            let vegetation_runs;

            if let Some(set) = &snapshot {
                // F4 快照：只重放上一实时帧的提交集合，绝不按游离相机重新剔除。
                draw_list = set.opaque.clone();
                water_runs = set.water.clone();
                vegetation_runs = set.vegetation.clone();
                culled = set.culled;
                far_tiles = set.far_tiles;
                occluded_cells = set.occluded_cells;
                in_view_cells = set.in_view_cells;
                triangles = draw_list
                    .iter()
                    .map(|r| r.count as usize / 3)
                    .sum::<usize>()
                    + water_runs
                        .iter()
                        .map(|r| r.count as usize / 3)
                        .sum::<usize>();
                draws = draw_list.iter().filter(|r| r.count > 0).count()
                    + water_runs.iter().filter(|r| r.count > 0).count();
                drawn = draw_list.iter().filter(|r| r.count > 0).count();
                cull_ms = cull_start.elapsed().as_secs_f32() * 1000.0;
            } else {
                draw_list = Vec::new();
                let mut water = Vec::new();
                for cluster in self
                    .clusters
                    .values()
                    .flatten()
                    .chain(self.retired.values())
                {
                    let offset = cluster.relative_offset([anchor.x, anchor.y, anchor.z]);
                    if !visible(offset + cluster.min_local, offset + cluster.max_local) {
                        culled += 1;
                        continue;
                    }

                    let mut run_start: Option<u32> = None;
                    let mut run_count = 0u32;
                    let mut cluster_draws = 0usize;

                    for c in &cluster.sections {
                        let min = offset + c.min_local;
                        let max = offset + c.max_local;
                        let in_frustum = visible(min, max);
                        in_view_cells += usize::from(in_frustum);
                        if capture && in_frustum {
                            candidates.push((c.id, min, max));
                        }
                        let occluded =
                            in_frustum && hidden.is_some_and(|s| s.hides(&c.id, displacement));
                        occluded_cells += usize::from(occluded);
                        if in_frustum && !occluded {
                            let distance = (c.water_count > 0 || c.translucent_count > 0)
                                .then(|| camera_local.distance_squared((min + max) * 0.5));
                            if c.translucent_count > 0 {
                                if self.settings.mode == RenderMode::Textured {
                                    water.push((
                                        distance.unwrap_or(0.0),
                                        DrawRun {
                                            pool: 0,
                                            pipeline: 3,
                                            material: 0,
                                            mesh: cluster.mesh,
                                            start: c.translucent_start,
                                            count: c.translucent_count,
                                            instance: cluster.origin_slot,
                                        },
                                    ));
                                } else {
                                    draw_list.push(DrawRun {
                                        pool: 0,
                                        pipeline: 0,
                                        material: 0,
                                        mesh: cluster.mesh,
                                        start: c.translucent_start,
                                        count: c.translucent_count,
                                        instance: cluster.origin_slot,
                                    });
                                    cluster_draws += 1;
                                }
                                triangles += c.translucent_count as usize / 3;
                            }
                            if c.water_count > 0 {
                                water.push((
                                    distance.unwrap_or(0.0),
                                    DrawRun {
                                        pool: 0,
                                        pipeline: 2,
                                        material: 0,
                                        mesh: cluster.mesh,
                                        start: c.water_start,
                                        count: c.water_count,
                                        instance: cluster.origin_slot,
                                    },
                                ));
                                triangles += c.water_count as usize / 3;
                            }
                            if c.index_count == 0 {
                                continue;
                            }
                            if run_start.is_none() {
                                run_start = Some(c.index_start);
                            }
                            run_count += c.index_count;
                            triangles += c.index_count as usize / 3;
                        } else if let Some(s) = run_start.take() {
                            draw_list.push(DrawRun {
                                pool: 0,
                                pipeline: 0,
                                material: 0,
                                mesh: cluster.mesh,
                                start: s,
                                count: run_count,
                                instance: cluster.origin_slot,
                            });
                            run_count = 0;
                            cluster_draws += 1;
                        }
                    }
                    if let Some(s) = run_start {
                        draw_list.push(DrawRun {
                            pool: 0,
                            pipeline: 0,
                            material: 0,
                            mesh: cluster.mesh,
                            start: s,
                            count: run_count,
                            instance: cluster.origin_slot,
                        });
                        cluster_draws += 1;
                    }

                    draws += cluster_draws;
                    drawn += usize::from(cluster_draws > 0);
                }
                for tile in self.tile_meshes.values() {
                    let offset = tile.relative_offset([anchor.x, anchor.y, anchor.z]);
                    let min = offset + tile.min_local;
                    let max = offset + tile.max_local;
                    let in_frustum = visible(min, max);
                    if !in_frustum {
                        culled += 1;
                        continue;
                    }
                    in_view_cells += 1;
                    if capture {
                        candidates.push((tile.hiz_id, min, max));
                    }
                    let occluded = hidden.is_some_and(|s| s.hides(&tile.hiz_id, displacement));
                    if occluded {
                        occluded_cells += 1;
                        continue;
                    }
                    let main_tile_count = if self.settings.mode == RenderMode::Textured {
                        tile.mesh.opaque_count
                    } else {
                        tile.mesh.opaque_count + tile.mesh.translucent_count
                    };
                    draw_list.push(DrawRun {
                        pool: 1,
                        pipeline: 0,
                        material: 0,
                        mesh: tile.mesh,
                        start: 0,
                        count: main_tile_count,
                        instance: tile.origin_slot,
                    });
                    if self.settings.mode == RenderMode::Textured && tile.mesh.translucent_count > 0
                    {
                        let distance = camera_local.distance_squared((min + max) * 0.5);
                        water.push((
                            distance,
                            DrawRun {
                                pool: 1,
                                pipeline: 3,
                                material: 0,
                                mesh: tile.mesh,
                                start: tile.mesh.opaque_count,
                                count: tile.mesh.translucent_count,
                                instance: tile.origin_slot,
                            },
                        ));
                    }
                    let water_offset = tile.mesh.opaque_count + tile.mesh.translucent_count;
                    if tile.mesh.index_count > water_offset {
                        let distance = camera_local.distance_squared((min + max) * 0.5);
                        water.push((
                            distance,
                            DrawRun {
                                pool: 1,
                                pipeline: 2,
                                material: 0,
                                mesh: tile.mesh,
                                start: water_offset,
                                count: tile.mesh.index_count - water_offset,
                                instance: tile.origin_slot,
                            },
                        ));
                    }
                    triangles += tile.mesh.index_count as usize / 3;
                    draws += 1;
                    drawn += 1;
                    far_tiles += 1;
                }
                draw_list.sort_unstable_by_key(DrawRun::sort_key);
                water.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                water_runs = water.into_iter().map(|(_, run)| run).collect();
                vegetation_runs = self
                    .vegetation_draws
                    .iter()
                    .copied()
                    .filter(|draw| {
                        draw.count > 0
                            && visible(
                                Vec3::from_array(draw.min_bounds) - anchor_f,
                                Vec3::from_array(draw.max_bounds) - anchor_f,
                            )
                    })
                    .collect();
                cull_ms = cull_start.elapsed().as_secs_f32() * 1000.0;
                next_live_submission = Some(SubmittedSet {
                    ready: true,
                    source_camera: camera.clone(),
                    opaque: draw_list.clone(),
                    water: water_runs.clone(),
                    vegetation: vegetation_runs.clone(),
                    culled,
                    far_tiles,
                    occluded_cells,
                    in_view_cells,
                });
            }
            // 在最后一次几何绘制后合并样本，水面沿用逐样本深度测试。
            let (color_view, resolve, final_store) = match &self.scene_msaa {
                Some(view) => (view, Some(scene_view), wgpu::StoreOp::Discard),
                None => (scene_view, None, wgpu::StoreOp::Store),
            };
            let scene_timers = timers.filter(|_| record_gpu);
            if scene_timers.is_some() {
                stamp_mask |= timing::Span::Main.bit() | timing::Span::Sky.bit();
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: if water_runs.is_empty() { resolve } else { None },
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: if water_runs.is_empty() {
                            final_store
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: scene_timers.map(timing::Timers::scene_writes),
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let mellow_scene = self.enhanced.is_some()
                && self.settings.mellow_display
                && self.settings.mode == RenderMode::Textured;
            let pipeline = match (self.settings.mode, &self.enhanced, mellow_scene, frozen) {
                (RenderMode::Textured, None, _, false) => &self.pipelines.classic,
                (RenderMode::Textured, None, _, true) => &self.pipelines.classic_snapshot,
                (_, _, true, true) => &self.pipelines.mellow_textured_snapshot_pipeline,
                (_, _, true, false) => &self.pipelines.mellow_textured_pipeline,
                (mode, _, false, true) => self.pipelines.get_snapshot(mode),
                (mode, _, false, false) => self.pipelines.get(mode),
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
            pass.set_bind_group(2, &self.origin_bind_group, &[]);
            if self.settings.mode == RenderMode::Textured
                && let Some(enhanced) = &self.enhanced
            {
                pass.set_bind_group(3, &enhanced.shadow_bind_group, &[]);
            }

            let mut page_binds = self.draw_runs(&mut pass, &draw_list);

            if !vegetation_runs.is_empty() {
                if let Some(enhanced) = &self.enhanced {
                    pass.set_pipeline(if mellow_scene {
                        &self.pipelines.mellow_vegetation_pipeline
                    } else {
                        &self.pipelines.vegetation_pipeline
                    });
                    pass.set_bind_group(3, &enhanced.shadow_bind_group, &[]);
                } else {
                    pass.set_pipeline(&self.pipelines.classic_vegetation);
                }
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_bind_group(1, &self.vegetation_bind_group, &[]);
                for draw in &vegetation_runs {
                    pass.draw(0..draw.vertices, draw.start..draw.start + draw.count);
                    triangles += (draw.vertices / 3 * draw.count) as usize;
                    draws += 1;
                }
            }

            // 只在深度仍为远平面的像素合成天空，透明水面随后覆盖。
            if let Some(timers) = scene_timers {
                timers.begin_sky(&mut pass);
            }
            pass.set_pipeline(if mellow_scene {
                &self.pipelines.mellow_sky_pipeline
            } else {
                &self.pipelines.sky_pipeline
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            if !water_runs.is_empty() {
                // The opaque depth is both sampled and tested. A read-only attachment
                // keeps the original depth intact for Hi-Z and post processing.
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("transparent-water"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: resolve,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: final_store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_bind_group(1, &self.atlas_bind_group, &[]);
                pass.set_bind_group(2, &self.origin_bind_group, &[]);
                let mut active_pipe: Option<u8> = None;
                let mut bound_pages: Option<(u8, u32, u32)> = None;
                for run in &water_runs {
                    if run.count == 0 {
                        continue;
                    }
                    if active_pipe != Some(run.pipeline) {
                        if run.pipeline == 3 {
                            if let Some(enhanced) = &self.enhanced {
                                pass.set_pipeline(match (mellow_scene, frozen) {
                                    (true, true) => {
                                        &self.pipelines.mellow_translucent_snapshot_pipeline
                                    }
                                    (true, false) => &self.pipelines.mellow_translucent_pipeline,
                                    (false, true) => &self.pipelines.translucent_snapshot_pipeline,
                                    (false, false) => &self.pipelines.translucent_pipeline,
                                });
                                pass.set_bind_group(3, &enhanced.shadow_bind_group, &[]);
                            } else {
                                pass.set_pipeline(if frozen {
                                    &self.pipelines.classic_translucent_snapshot
                                } else {
                                    &self.pipelines.classic_translucent
                                });
                            }
                        } else {
                            pass.set_pipeline(if mellow_scene {
                                &self.pipelines.mellow_water_pipeline
                            } else {
                                &self.pipelines.water_pipeline
                            });
                            pass.set_bind_group(3, &self.water_depth, &[]);
                        }
                        active_pipe = Some(run.pipeline);
                    }
                    let pages = (run.pool, run.mesh.vertex.page, run.mesh.index.page);
                    let pool = if run.pool == 0 {
                        &self.cluster_pool
                    } else {
                        &self.tile_pool
                    };
                    if bound_pages != Some(pages) {
                        pool.bind_pages(&mut pass, run.mesh.vertex.page, run.mesh.index.page);
                        bound_pages = Some(pages);
                        page_binds += 1;
                    }
                    pool.draw_range_on_pages(
                        &mut pass,
                        &run.mesh,
                        run.start,
                        run.count,
                        run.instance,
                    );
                    draws += 1;
                }
            }
            binds = page_binds;
        }

        // 场景先写进 HDR，再统一曝光、泛光和色调映射；调试模式只做直通拷贝。
        let passthrough = !self.settings.enhanced_lighting
            || !self.post_enabled
            || self.settings.mode != RenderMode::Textured;
        let (post_begin, post_end) = if passthrough {
            (
                None,
                render_stamp(timers, record_gpu, &mut stamp_mask, timing::Span::Post),
            )
        } else if let (true, Some(timers)) = (record_gpu, timers) {
            stamp_mask |= timing::Span::Post.bit();
            (
                Some(timers.begin_writes(timing::Span::Post)),
                Some(timers.end_writes(timing::Span::Post)),
            )
        } else {
            (None, None)
        };
        let mellow_params = mellow_core::DisplayParams::new(
            [width, height],
            view_proj,
            camera_local,
            sun,
            weather.overcast,
            fog_coverage,
        );
        self.post.encode(
            &gpu.queue,
            &mut encoder,
            &view,
            passthrough,
            daylight,
            view_proj.inverse().to_cols_array_2d(),
            &mellow_params,
            post_begin,
            post_end,
        );

        self.stats = RenderStats {
            clusters: self.clusters.len() + self.retired.len(),
            drawn,
            far_tiles,
            culled,
            occluded_cells,
            in_view_cells,
            cull_ms,
            hiz_ms,
            mesh_build_ms: self.mesh_build_ms,
            upload_ms: self.upload_ms,
            upload_bytes: self.upload_bytes,
            drawn_vertices: triangles * 2,
            gpu_ms: self
                .timers
                .as_ref()
                .map_or([-1.0; timing::SPANS], timing::Timers::last),
            triangles,
            draws,
            binds,
            vegetation_instances: self.vegetation_instances,
            vegetation_draws: self.vegetation_draws.len(),
            vegetation_upload_bytes: self.vegetation_upload_bytes,
            vegetation_coverage_tiles: self.vegetation_coverage_tiles,
            vegetation_macro_tiles: self.vegetation_macro_tiles,
        };

        if capture {
            let writes = compute_stamp(timers, record_gpu, &mut stamp_mask, timing::Span::Hiz);
            self.hiz.as_mut().unwrap().capture(
                &mut encoder,
                view_proj,
                camera,
                world_eye,
                geometry_generation,
                writes,
                candidates,
            );
        }

        if !ui.is_empty() {
            let (w, h) = gpu.size();
            self.hud.begin((w as f32, h as f32));
            if let Some(view) = ui.menu {
                menu::draw(&mut self.hud, (w, h), view);
            } else if let Some(trends) = ui.trends {
                self.hud.trends(trends, w, h);
            } else if let Some(text) = ui.overlay {
                let lines: Vec<&str> = text.lines().collect();

                let scale = 2.0f32;
                let line_h = 8.0 * scale + 2.0;
                let pad = 6.0f32;
                let text_w = lines
                    .iter()
                    .map(|l| self.hud.text_width(scale, l))
                    .fold(0.0_f32, f32::max);
                let box_w = text_w + pad * 2.0;
                let box_h = lines.len() as f32 * line_h + pad * 2.0;

                self.hud.rect(8.0, 8.0, box_w, box_h, [0.0, 0.0, 0.0, 0.55]);
                for (i, line) in lines.iter().enumerate() {
                    self.hud.text(
                        8.0 + pad,
                        8.0 + pad + i as f32 * line_h,
                        scale,
                        [1.0, 1.0, 1.0, 1.0],
                        line,
                    );
                }
            }
            if let Some(view) = ui.inventory {
                crate::ui::inventory::draw(&mut self.hud, (w, h), view);
            }
            if let Some(console) = ui.console {
                let bottom = if ui.inventory.is_some() {
                    h.saturating_sub(112)
                } else {
                    h
                };
                crate::ui::console::draw(&mut self.hud, (w, bottom), console);
            }
            self.hud.finish(&gpu.device, &gpu.queue);

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: render_stamp(
                    timers,
                    record_gpu,
                    &mut stamp_mask,
                    timing::Span::Hud,
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.hud.draw(&mut pass);
        }

        if let Some(t) = &mut self.timers {
            t.resolve(&mut encoder, stamp_mask);
        }
        let submit = crate::runtime_log::SUBMIT.start();
        gpu.queue.submit(std::iter::once(encoder.finish()));
        drop(submit);
        if let Some(frame) = frame {
            let _timer = crate::runtime_log::PRESENT.start();
            gpu.queue.present(frame);
        }
        if let Some(t) = &mut self.timers {
            t.poll();
        }
        if let Some(submission) = next_live_submission {
            self.live_submission = submission;
            if pending_snapshot {
                self.snapshot = Some(self.live_submission.clone());
                self.snapshot_pending = false;
            }
        }
        true
    }
}

/// 为某个 render pass 申请一对时间戳查询；`record` 为假时不占用查询槽。
fn render_stamp<'a>(
    timers: Option<&'a timing::Timers>,
    record: bool,
    mask: &mut u16,
    span: timing::Span,
) -> Option<wgpu::RenderPassTimestampWrites<'a>> {
    if !record {
        return None;
    }
    *mask |= span.bit();
    timers.map(|t| t.render_writes(span))
}

fn compute_stamp<'a>(
    timers: Option<&'a timing::Timers>,
    record: bool,
    mask: &mut u16,
    span: timing::Span,
) -> Option<wgpu::ComputePassTimestampWrites<'a>> {
    if !record {
        return None;
    }
    *mask |= span.bit();
    timers.map(|t| t.compute_writes(span))
}

#[cfg(test)]
#[test]
fn view_basis_always_tracks_the_camera_being_rendered() {
    let first_person = Camera::new(Vec3::new(4.0, 40.0, -8.0), 0.5, -0.7);
    let observer = Camera::new(Vec3::new(30.0, 52.0, -40.0), 1.1, -0.2);
    let aspect = 16.0 / 9.0;
    let basis = ViewBasis::new(&observer, aspect);
    assert_eq!(basis.anchor, observer.anchor());
    assert_eq!(basis.world_eye, observer.position);
    assert_eq!(basis.local_eye, observer.position - basis.anchor_f);
    assert_eq!(
        basis.view_proj,
        observer.view_proj_relative(basis.anchor, aspect)
    );
    assert_ne!(
        basis.view_proj,
        first_person.view_proj_relative(basis.anchor, aspect)
    );
}

#[cfg(test)]
#[test]
#[ignore = "需要可用的 wgpu 离屏设备"]
fn lighting_toggle_restores_classic_sky_and_releases_shadow_maps() {
    use crate::settings::{Air, Settings};
    use crate::texture::MaterialLibrary;
    use crate::world::World;

    let mut gpu = GpuContext::headless(320, 180);
    let materials = MaterialLibrary::builtins();
    let mut settings = Settings {
        atmosphere: Air::Fog,
        ..Settings::default()
    };
    let options = super::RendererOptions {
        greedy: true,
        post: false,
        terrain_seed: 42,
        show_clouds: true,
    };
    let mut renderer = Renderer::new(&gpu, materials, &settings, options);
    renderer.enable_capture(&gpu, 320, 180);
    let world = World::new(42);
    let camera = Camera::default();
    let classic_bytes = renderer.memory_usage().gpu_bytes_estimate;
    let mut frame = |enhanced| {
        settings.enhanced_lighting = enhanced;
        renderer.apply_settings(&gpu, &settings);
        renderer.update_environment(&world, camera.position);
        assert_eq!(renderer.aerial_perspective().is_some(), enhanced);
        assert_eq!(renderer.enhanced.is_some(), enhanced);
        assert_eq!(
            renderer.memory_usage().gpu_bytes_estimate > classic_bytes,
            enhanced
        );
        renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
        renderer.read_capture(&gpu).unwrap().2
    };
    let classic = frame(false);
    let fog = frame(true);
    assert!(classic != fog);
    assert!(classic == frame(false));
    assert!(fog == frame(true));

    // 同一场景仅切换云的合成，确保天空管线仍能读到云量，且不会改写天气。
    settings.atmosphere = Air::Overcast;
    renderer.apply_settings(&gpu, &settings);
    renderer.set_time(21_600.0);
    renderer.freeze_time(true);
    let horizon = Camera::new(Vec3::new(0.0, 140.0, 0.0), 0.0, 4.0_f32.to_radians());
    renderer.update_environment(&world, horizon.position);
    let mut panorama = |show_clouds| {
        renderer.show_clouds = show_clouds;
        renderer.render(&mut gpu, &horizon, crate::ui::UiFrame::default());
        renderer.read_capture(&gpu).unwrap().2
    };
    let cloudy = panorama(true);
    assert!(cloudy != panorama(false));
    assert!(cloudy == panorama(true));
}

#[cfg(test)]
#[test]
#[ignore = "需要可用的 wgpu 离屏设备"]
fn mellow_display_switches_and_resizes_without_replacing_sun_shadows() {
    use crate::settings::{Air, Lighting, Settings};
    use crate::texture::MaterialLibrary;

    let mut gpu = GpuContext::headless(320, 180);
    let mut settings = Settings {
        atmosphere: Air::Clear,
        hiz: false,
        ..Settings::default()
    };
    settings.select_lighting(Lighting::Mellow);
    let options = super::RendererOptions {
        greedy: true,
        post: true,
        terrain_seed: 42,
        show_clouds: true,
    };
    let mut renderer = Renderer::new(&gpu, MaterialLibrary::builtins(), &settings, options);
    let camera = Camera::default();
    let shadow = renderer.enhanced.as_ref().unwrap().shadow_views[0].clone();
    for (width, height) in [(320, 180), (241, 377)] {
        gpu.resize(width, height);
        renderer.resize(&gpu);
        renderer.enable_capture(&gpu, width, height);
        let sample = |renderer: &mut Renderer, gpu: &mut GpuContext| {
            assert!(renderer.render(gpu, &camera, crate::ui::UiFrame::default()));
            let (w, h, pixels) = renderer.read_capture(gpu).unwrap();
            assert_eq!((w, h), (width, height));
            pixels
        };
        let mellow = sample(&mut renderer, &mut gpu);
        let bytes = renderer.post.byte_size();
        settings.select_lighting(Lighting::Enhanced);
        renderer.apply_settings(&gpu, &settings);
        assert!(renderer.post.byte_size() < bytes);
        assert!(mellow != sample(&mut renderer, &mut gpu));
        settings.mode = RenderMode::Normal;
        renderer.apply_settings(&gpu, &settings);
        let direct = sample(&mut renderer, &mut gpu);
        settings.select_lighting(Lighting::Mellow);
        renderer.apply_settings(&gpu, &settings);
        assert!(direct == sample(&mut renderer, &mut gpu));
        settings.mode = RenderMode::Textured;
        renderer.apply_settings(&gpu, &settings);
        assert!(mellow == sample(&mut renderer, &mut gpu));
        assert_eq!(renderer.post.byte_size(), bytes);
        assert_eq!(renderer.enhanced.as_ref().unwrap().shadow_views[0], shadow);
    }
    let bytes = renderer.post.byte_size();
    settings.select_lighting(Lighting::Classic);
    renderer.apply_settings(&gpu, &settings);
    assert!(renderer.post.byte_size() < bytes && renderer.enhanced.is_none());
}

#[cfg(test)]
#[test]
#[ignore = "需要可用的 wgpu 离屏设备"]
fn snapshot_replays_frozen_submission_from_the_observer_camera() {
    use crate::settings::Settings;
    use crate::texture::MaterialLibrary;

    let mut gpu = GpuContext::headless(320, 180);
    let materials = MaterialLibrary::builtins();
    let settings = Settings::default();
    let options = super::RendererOptions {
        greedy: true,
        post: false,
        terrain_seed: 42,
        show_clouds: true,
    };
    let mut renderer = Renderer::new(&gpu, materials, &settings, options);
    renderer.enable_capture(&gpu, 320, 180);
    let first_person = Camera::default();
    let observer = Camera::new(
        first_person.position + Vec3::new(30.0, 25.0, -20.0),
        first_person.yaw + 1.1,
        0.25,
    );

    renderer.render(&mut gpu, &first_person, crate::ui::UiFrame::default());
    let normal = renderer.read_capture(&gpu).unwrap().2;
    assert!(renderer.live_submission.ready);
    renderer.begin_snapshot();
    let frozen = renderer
        .snapshot
        .clone()
        .expect("F4 snapshot should be latched");
    assert_eq!(frozen.source_camera.position, first_person.position);
    renderer.render(&mut gpu, &observer, crate::ui::UiFrame::default());
    let free = renderer.read_capture(&gpu).unwrap().2;
    assert!(
        normal != free,
        "游离相机只改变观察矩阵，不应停留在第一人称画面"
    );
    let after = renderer.snapshot.as_ref().unwrap();
    assert_eq!(after.source_camera.position, first_person.position);
    assert_eq!(after.opaque.len(), frozen.opaque.len());
    renderer.end_snapshot();
    assert!(renderer.snapshot.is_none());
}

#[cfg(test)]
#[test]
#[ignore = "需要可用的 wgpu 离屏设备"]
fn snapshot_geometry_is_not_recullled_or_captured_for_the_observer() {
    use crate::settings::Settings;
    use crate::texture::MaterialLibrary;
    use crate::world::{MapKind, World, terrain::TerrainConfig};

    let mut gpu = GpuContext::headless(320, 180);
    let materials = MaterialLibrary::builtins();
    let settings = Settings::default();
    let options = super::RendererOptions {
        greedy: true,
        post: false,
        terrain_seed: 0,
        show_clouds: true,
    };
    let mut renderer = Renderer::new(&gpu, materials, &settings, options);
    let kind = MapKind::named("occlusion-test").unwrap();
    let mut world = World::with_map(TerrainConfig::from_seed(0), kind.clone());
    let camera = crate::app::initial_camera(&kind, &world);
    let center = crate::world::coords::ChunkPos::from_block(
        camera.position.x as i32,
        camera.position.z as i32,
    );
    let refined = world.stream(
        center,
        64,
        160,
        1024,
        1024,
        Instant::now() + std::time::Duration::from_secs(10),
    );
    renderer.update(&gpu, &world, &refined, center, 64, 64, 160);
    renderer.enable_capture(&gpu, 320, 180);
    renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
    let deadline = Instant::now() + std::time::Duration::from_secs(2);
    while renderer.stats.occluded_cells == 0 && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
        renderer.update(&gpu, &world, &[], center, 64, 64, 160);
        renderer.render(&mut gpu, &camera, crate::ui::UiFrame::default());
    }
    assert!(
        renderer.stats.occluded_cells > 0,
        "遮挡测试场应产生已由 Hi-Z 剔除的单元"
    );
    let live = renderer.live_submission.clone();
    assert!(live.ready && !live.opaque.is_empty());

    renderer.begin_snapshot();
    let frozen = renderer.snapshot.clone().unwrap();
    let mut observer = camera.clone();
    observer.position += Vec3::new(400.0, 50.0, -300.0);
    observer.yaw += std::f32::consts::PI;
    renderer.render(&mut gpu, &observer, crate::ui::UiFrame::default());

    let after = renderer.snapshot.clone().unwrap();
    assert_eq!(after.opaque.len(), frozen.opaque.len());
    assert_eq!(after.water.len(), frozen.water.len());
    assert_eq!(after.source_camera.position, camera.position);
    assert!(
        renderer.stats.draws > 0,
        "观察相机背对场景时仍应重放冻结提交列表"
    );
    assert!(frozen.occluded_cells > 0);
    assert_eq!(renderer.stats.occluded_cells, frozen.occluded_cells);
}
