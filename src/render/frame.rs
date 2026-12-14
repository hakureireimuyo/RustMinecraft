use std::time::Instant;

use glam::{IVec3, Mat4};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::frustum::Frustum;
use crate::render::uniforms::Globals;
use crate::render_mode::RenderMode;
use crate::ui::menu;

use super::{RenderStats, Renderer, hiz, shadow, sky, timing};

impl Renderer {
    fn draw_shadow_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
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
                view: &self.shadow_views[cascade],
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
        pass.set_bind_group(3, &self.cascade_bind_groups[cascade], &[]);
        let cluster_pool = &self.cluster_pool;
        for cluster in self
            .clusters
            .values()
            .flatten()
            .chain(self.retired.values())
        {
            // 投影物可能在相机视锥之外，只按太阳视锥剔除。
            let offset = cluster.relative_offset([anchor.x, anchor.y, anchor.z]);
            if light_frustum.intersects_aabb(offset + cluster.min_local, offset + cluster.max_local) {
                cluster_pool.draw(&mut pass, &cluster.mesh, cluster.origin_slot);
            }
        }
        let pool = &self.tile_pool;
        for tile in self.tile_meshes.values() {
            let offset = tile.relative_offset([anchor.x, anchor.y, anchor.z]);
            if light_frustum.intersects_aabb(offset + tile.min_local, offset + tile.max_local) {
                pool.draw(&mut pass, &tile.mesh, tile.origin_slot);
            }
        }
    }

    pub fn render(
        &mut self,
        gpu: &mut GpuContext,
        camera: &Camera,
        ui: crate::ui::UiFrame<'_>,
        // 自由视角：冻结上一次正常视角的剔除结果与光照，只换渲染相机。
        frozen_view: Option<&Camera>,
    ) {
        self.cluster_frame = self.cluster_frame.wrapping_add(1);
        self.cluster_pool.reclaim(self.cluster_frame);
        self.prepare_origin_buffer(gpu);
        // 渲染坐标统一减去相机整数锚点，相机跨大坐标时矩阵与顶点仍保持小数精度。
        let anchor = camera.anchor();
        let anchor_f = anchor.as_vec3();
        let view_proj = camera.view_proj_relative(anchor, gpu.aspect_ratio());
        let snapshot_view = frozen_view.is_some();
        // 冻结模式下沿用冻结相机的视锥与 Hi-Z，才能看到「正常视角实际提交了什么」。
        let culling_camera = frozen_view.unwrap_or(camera);
        let culling_view_proj = culling_camera.view_proj_relative(anchor, gpu.aspect_ratio());
        let culling_eye = culling_camera.position - anchor_f;
        // Time zero is daylight with an oblique sun, so terrain relief stays visible in previews.
        let elapsed = self.clock.now();
        let time_seconds = if snapshot_view {
            *self.snapshot_time.get_or_insert(elapsed)
        } else {
            self.snapshot_time = None;
            elapsed
        };
        let sun = shadow::sun_direction(time_seconds);
        let atmosphere = sky::Atmosphere::from_sun(sun);
        let daylight = atmosphere.daylight;
        // 直射光已经落到地平线以下时不必再画阴影贴图。
        let shadows = self.settings.shadows
            && self.settings.mode == RenderMode::Textured
            && atmosphere.sun_intensity > 0.02;
        let shadow_sun = shadow::sun_direction((time_seconds * 2.0).floor() * 0.5);
        let shadow_matrices = if shadows {
            std::array::from_fn(|index| {
                shadow::light_matrix(culling_eye, shadow_sun, shadow::RADII[index])
            })
        } else {
            [Mat4::IDENTITY; shadow::CASCADES]
        };
        let (width, height) = gpu.size();
        let snapshot_backface_culling =
            snapshot_view && self.pipelines.culls_backfaces(self.settings.mode);
        // 预览保留原来的「按远裁剪面取比例」的雾；游戏内雾由 LOD 分层决定。
        // S5 远景瓦片启用后，雾延伸到新的粗覆盖半径，避免远瓦片被近景雾完全吞掉。
        let (fog_start, fog_end) = if self.preview {
            (camera.zfar * 0.12, camera.zfar * 0.88)
        } else if self.tile_far_radius > self.layout.extent_blocks() {
            (
                (self.tile_far_radius * 0.5).max(self.layout.fog_blocks().0),
                self.tile_far_radius * 0.95,
            )
        } else {
            self.layout.fog_blocks()
        };
        let camera_local = camera.position - anchor_f;
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos_far: camera_local.extend(camera.zfar).to_array(),
            camera_anchor: [anchor.x, anchor.y, anchor.z, 0],
            snapshot_face_camera: culling_eye
                .extend(if snapshot_backface_culling { 1.0 } else { 0.0 })
                .to_array(),
            sky_color: atmosphere.horizon.extend(1.0).to_array(),
            sky_light: atmosphere.ambient.extend(atmosphere.ambient_scale).to_array(),
            sun_light: atmosphere.sun_color.extend(atmosphere.sun_intensity).to_array(),
            horizon_color: atmosphere.horizon.extend(1.0).to_array(),
            zenith_color: atmosphere.zenith.extend(1.0).to_array(),
            light_view_proj: shadow_matrices.map(|matrix| matrix.to_cols_array_2d()),
            sun: sun.extend(if shadows { 1.0 } else { 0.0 }).to_array(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            sky_params: [width as f32, height as f32, time_seconds, daylight],
            sky_phase: [atmosphere.night, atmosphere.twilight, 0.0, 0.0],
            fog: [fog_start, fog_end, 0.0, 0.0],
            shadow_splits: shadow::splits(),
            material_flags: [self.settings.parallax as u32, self.settings.surface_shading as u32, 0, 0],
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        self.post.rebuild(&gpu.device, &gpu.queue, gpu.size());

        let (view, frame) = if let Some(target) = &self.capture {
            (target.view.clone(), None)
        } else {
            let surface = gpu
                .surface
                .as_ref()
                .expect("窗口渲染缺少 surface（离屏渲染应启用 capture 目标）");
            let frame = match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame)
                | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                wgpu::CurrentSurfaceTexture::Outdated => {
                    gpu.reconfigure();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    log::warn!("surface lost");
                    gpu.reconfigure();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return;
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    log::error!("surface validation error");
                    return;
                }
            };
            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            (view, Some(frame))
        };

        let culling_frustum = Frustum::from_view_proj(culling_view_proj);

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
        // 冻结模式下不再持续采样，也不按相机位移作废缓存：画的就是冻结那一刻的可见集合。
        // 进入冻结时补采一次，确保看到的是当前画面而不是最多 0.5 秒前的旧结果。
        let ready = self.hiz.as_mut().is_some_and(|h| h.prepare(Instant::now()));
        let capture = if snapshot_view {
            let force =
                self.frozen_captures > 0 && self.hiz.as_ref().is_some_and(hiz::HiZ::idle);
            if force {
                self.frozen_captures -= 1;
            }
            force
        } else {
            ready
        };
        let hidden = self.hiz.as_ref().map(hiz::HiZ::hidden);
        let hiz_ms = self.hiz.as_ref().map_or(0.0, hiz::HiZ::last_ms);
        let displacement = if snapshot_view {
            0.0
        } else {
            hidden.map_or(0.0, |s| s.displacement_squared(culling_eye))
        };
        let mut candidates = Vec::new();

        // 只有上一帧的时间戳已经读回来，才录制新的一帧，避免覆盖暂存缓冲。
        let timers = self.timers.as_ref();
        let record_gpu = timers.is_some_and(timing::Timers::idle);
        let mut stamp_mask = 0u16;

        if shadows {
            for (index, matrix) in shadow_matrices.iter().enumerate() {
                if self.shadow_matrix[index] == Some(*matrix) {
                    continue;
                }
                gpu.queue.write_buffer(
                    &self.cascade_buffers[index],
                    0,
                    bytemuck::bytes_of(&shadow::CascadeUniform {
                        view_proj: matrix.to_cols_array_2d(),
                    }),
                );
                let writes =
                    render_stamp(timers, record_gpu, &mut stamp_mask, timing::Span::Shadow);
                self.draw_shadow_map(&mut encoder, index, *matrix, anchor, writes);
            }
            self.shadow_matrix = shadow_matrices.map(Some);
        }

        let scene_view = self.post.scene_view();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: render_stamp(
                    timers,
                    record_gpu,
                    &mut stamp_mask,
                    timing::Span::Sky,
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipelines.sky_pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: if capture { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: render_stamp(
                    timers,
                    record_gpu,
                    &mut stamp_mask,
                    timing::Span::Main,
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let pipeline = if snapshot_view {
                self.pipelines.get_snapshot(self.settings.mode)
            } else {
                self.pipelines.get(self.settings.mode)
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
            pass.set_bind_group(2, &self.origin_bind_group, &[]);
            pass.set_bind_group(3, &self.shadow_bind_group, &[]);

            let cull_start = Instant::now();
            let cluster_pool = &self.cluster_pool;
            for cluster in self.clusters.values().flatten().chain(self.retired.values()) {
                let offset = cluster.relative_offset([anchor.x, anchor.y, anchor.z]);
                if !culling_frustum.intersects_aabb(
                    offset + cluster.min_local,
                    offset + cluster.max_local,
                ) {
                    culled += 1;
                    continue;
                }

                // 相邻可见子区块共享一次 draw。
                cluster_pool.bind(&mut pass, &cluster.mesh);

                let mut run_start: Option<u32> = None;
                let mut run_count = 0u32;
                let mut runs = 0usize;

                for c in &cluster.sections {
                    let min = offset + c.min_local;
                    let max = offset + c.max_local;
                    let in_frustum = culling_frustum.intersects_aabb(min, max);
                    in_view_cells += usize::from(in_frustum);
                    if capture && in_frustum {
                        candidates.push((c.id, min, max));
                    }
                    let occluded = in_frustum
                        && hidden.is_some_and(|s| s.hides(&c.id, displacement));
                    occluded_cells += usize::from(occluded);
                    if in_frustum && !occluded {
                        if run_start.is_none() {
                            run_start = Some(c.index_start);
                        }
                        run_count += c.index_count;
                        triangles += c.index_count as usize / 3;
                    } else if let Some(s) = run_start.take() {
                        cluster_pool.draw_range(&mut pass, &cluster.mesh, s, run_count, cluster.origin_slot);
                        run_count = 0;
                        runs += 1;
                    }
                }
                if let Some(s) = run_start {
                    cluster_pool.draw_range(&mut pass, &cluster.mesh, s, run_count, cluster.origin_slot);
                    runs += 1;
                }

                draws += runs;
                drawn += usize::from(runs > 0);
            }
            let pool = &self.tile_pool;
            for tile in self.tile_meshes.values() {
                let offset = tile.relative_offset([anchor.x, anchor.y, anchor.z]);
                let min = offset + tile.min_local;
                let max = offset + tile.max_local;
                if !culling_frustum.intersects_aabb(min, max) {
                    culled += 1;
                    continue;
                }
                let nearest = culling_eye.clamp(min, max);
                if culling_eye.distance(nearest) < self.tile_near_radius {
                    continue;
                }
                pool.draw(&mut pass, &tile.mesh, tile.origin_slot);
                triangles += tile.mesh.index_count as usize / 3;
                draws += 1;
                drawn += 1;
                far_tiles += 1;
            }
            cull_ms = cull_start.elapsed().as_secs_f32() * 1000.0;

        }

        // 场景先写进 HDR，再统一曝光、泛光和色调映射；调试模式只做直通拷贝。
        let (post_begin, post_end) = if let (true, Some(timers)) = (record_gpu, timers) {
            stamp_mask |= timing::Span::Post.bit();
            (
                Some(timers.begin_writes(timing::Span::Post)),
                Some(timers.end_writes(timing::Span::Post)),
            )
        } else {
            (None, None)
        };
        self.post.encode(
            &gpu.queue,
            &mut encoder,
            &view,
            !self.post_enabled || self.settings.mode != RenderMode::Textured,
            time_seconds,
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
            gpu_ms: self.timers.as_ref().map_or([-1.0; timing::SPANS], timing::Timers::last),
            triangles,
            draws,
        };

        if capture {
            let writes = compute_stamp(timers, record_gpu, &mut stamp_mask, timing::Span::Hiz);
            self.hiz
                .as_mut()
                .unwrap()
                .capture(&mut encoder, culling_view_proj, camera, culling_eye, writes, candidates);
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
            let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
            let box_w = max_chars as f32 * 8.0 * scale + pad * 2.0;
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
            if let Some(console) = ui.console {
                crate::ui::console::draw(&mut self.hud, (w, h), console);
            }
            self.hud.finish(&gpu.queue);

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
        gpu.queue.submit(std::iter::once(encoder.finish()));
        if let Some(frame) = frame {
            gpu.queue.present(frame);
        }
        if let Some(t) = &mut self.timers {
            t.poll();
        }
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
