use std::time::Instant;

use glam::{Mat4, Vec3};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::frustum::Frustum;
use crate::render::modes::RenderMode;
use crate::render::uniforms::Globals;
use crate::settings::{Action, MenuLayout, Settings};

use super::{RenderStats, Renderer, hiz, shadow, timing};

impl Renderer {
    fn draw_shadow_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        matrix: Mat4,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let light_frustum = Frustum::from_view_proj(matrix);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun-shadow-pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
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
        for cluster in self
            .clusters
            .values()
            .flatten()
            .chain(self.retired.values())
        {
            // 投影物可能在相机视锥之外，只按太阳视锥剔除。
            if light_frustum.intersects_aabb(cluster.min, cluster.max) {
                pass.set_bind_group(2, &cluster.bind_group, &[]);
                cluster.mesh.draw(&mut pass);
            }
        }
    }

    pub fn render(
        &mut self,
        gpu: &mut GpuContext,
        camera: &Camera,
        overlay: Option<&str>,
        trends: Option<&crate::metrics::Trends>,
        menu: Option<(&Settings, bool, Option<Action>)>,
        // 自由视角：冻结上一次正常视角的剔除结果与光照，只换渲染相机。
        frozen_view: Option<&Camera>,
    ) {
        let view_proj = camera.view_proj(gpu.aspect_ratio());
        let snapshot_view = frozen_view.is_some();
        // 冻结模式下沿用冻结相机的视锥与 Hi-Z，才能看到「正常视角实际提交了什么」。
        let culling_camera = frozen_view.unwrap_or(camera);
        let culling_view_proj = culling_camera.view_proj(gpu.aspect_ratio());
        // Time zero is daylight with an oblique sun, so terrain relief stays visible in previews.
        let elapsed = self.day_cycle_start.map_or(0.0, |start| start.elapsed().as_secs_f32());
        let time_seconds = if snapshot_view {
            *self.snapshot_time.get_or_insert(elapsed)
        } else {
            self.snapshot_time = None;
            elapsed
        };
        let sun = shadow::sun_direction(time_seconds);
        let daylight = shadow::daylight(sun.y);
        let shadows = self.shadows_enabled && self.mode == RenderMode::Textured && daylight > 0.02;
        let shadow_sun = shadow::sun_direction((time_seconds * 2.0).floor() * 0.5);
        let light_view_proj = if shadows {
            shadow::light_matrix(culling_camera.position, shadow_sun)
        } else {
            Mat4::IDENTITY
        };
        let twilight = 1.0 - (sun.y.abs() / 0.48).clamp(0.0, 1.0);
        let horizon = Vec3::new(0.012, 0.020, 0.060)
            .lerp(Vec3::new(0.34, 0.62, 0.88), daylight)
            .lerp(
                Vec3::new(0.95, 0.30, 0.10),
                twilight * 4.0 * daylight * (1.0 - daylight),
            );
        let (width, height) = gpu.size();
        let snapshot_backface_culling =
            snapshot_view && self.pipelines.culls_backfaces(self.mode);
        // 预览保留原来的「按远裁剪面取比例」的雾；游戏内雾由 LOD 分层决定。
        let (fog_start, fog_end) = if self.preview {
            (camera.zfar * 0.12, camera.zfar * 0.88)
        } else {
            self.layout.fog_blocks()
        };
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos_far: camera.position.extend(camera.zfar).to_array(),
            snapshot_face_camera: culling_camera
                .position
                .extend(if snapshot_backface_culling { 1.0 } else { 0.0 })
                .to_array(),
            sky_color: horizon.extend(1.0).to_array(),
            light_view_proj: light_view_proj.to_cols_array_2d(),
            sun: sun.extend(if shadows { 1.0 } else { 0.0 }).to_array(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            sky_params: [width as f32, height as f32, time_seconds, daylight],
            fog: [fog_start, fog_end, 0.0, 0.0],
            material_flags: [self.parallax as u32, self.surface_shading as u32, 0, 0],
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        let frame = match gpu.surface.get_current_texture() {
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
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return,
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("surface validation error");
                return;
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let culling_frustum = Frustum::from_view_proj(culling_view_proj);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        let mut drawn = 0usize;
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
            hidden.map_or(0.0, |s| s.displacement_squared(culling_camera.position))
        };
        let mut candidates = Vec::new();

        // 只有上一帧的时间戳已经读回来，才录制新的一帧，避免覆盖暂存缓冲。
        let timers = self.timers.as_ref();
        let record_gpu = timers.is_some_and(timing::Timers::idle);
        let mut stamp_mask = 0u16;

        if shadows && self.shadow_matrix != Some(light_view_proj) {
            let writes = render_stamp(timers, record_gpu, &mut stamp_mask, timing::Span::Shadow);
            self.draw_shadow_map(&mut encoder, light_view_proj, writes);
            self.shadow_matrix = Some(light_view_proj);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
                    view: &view,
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
                self.pipelines.get_snapshot(self.mode)
            } else {
                self.pipelines.get(self.mode)
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
            pass.set_bind_group(3, &self.shadow_bind_group, &[]);

            let cull_start = Instant::now();
            for cluster in self.clusters.values().flatten().chain(self.retired.values()) {
                if !culling_frustum.intersects_aabb(cluster.min, cluster.max) {
                    culled += 1;
                    continue;
                }

                // 相邻可见子区块共享一次 draw。
                pass.set_bind_group(2, &cluster.bind_group, &[]);
                cluster.mesh.bind(&mut pass);

                let mut run_start: Option<u32> = None;
                let mut run_count = 0u32;
                let mut runs = 0usize;

                for c in &cluster.sections {
                    let in_frustum = culling_frustum.intersects_aabb(c.min, c.max);
                    in_view_cells += usize::from(in_frustum);
                    if capture && in_frustum {
                        candidates.push((c.id, c.min, c.max));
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
                        cluster.mesh.draw_range(&mut pass, s, run_count);
                        run_count = 0;
                        runs += 1;
                    }
                }
                if let Some(s) = run_start {
                    cluster.mesh.draw_range(&mut pass, s, run_count);
                    runs += 1;
                }

                draws += runs;
                drawn += usize::from(runs > 0);
            }
            cull_ms = cull_start.elapsed().as_secs_f32() * 1000.0;

        }

        self.stats = RenderStats {
            clusters: self.clusters.len() + self.retired.len(),
            drawn,
            culled,
            occluded_cells,
            in_view_cells,
            cull_ms,
            hiz_ms,
            mesh_build_ms: self.mesh_build_ms,
            upload_ms: self.upload_ms,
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
                .capture(&mut encoder, culling_view_proj, camera, writes, candidates);
        }

        if menu.is_some() || trends.is_some() || overlay.is_some() {
            let (w, h) = gpu.size();
            self.hud.begin((w as f32, h as f32));
            if let Some((settings, natural, hover)) = menu {
                let MenuLayout {x, y, scale: s} = MenuLayout::new((w,h));
                let width = MenuLayout::WIDTH;
                self.hud.rect(0.0, 0.0, w as f32, h as f32, [0.0,0.0,0.0,0.5]);
                self.hud.rect(x, y, width*s, MenuLayout::HEIGHT*s, [0.06,0.07,0.09,0.95]);
                self.hud.text(x+(width-64.0)*s/2.0, y+5.0*s, s, [1.0;4], "SETTINGS");
                for (i, action) in Action::ROWS.into_iter().enumerate() {
                    let top = y+(MenuLayout::HEADER+i as f32*MenuLayout::ROW)*s;
                    let disabled = action == Action::Generation && !natural;
                    let color = if !disabled && Some(action) == hover { [0.23,0.36,0.46,1.0] } else { [0.16,0.18,0.2,1.0] };
                    self.hud.rect(x+4.0*s, top, (width-8.0)*s, (MenuLayout::ROW-2.0)*s, color);
                    let label = action.label(settings, natural);
                    let ink = if disabled { [0.6,0.6,0.6,1.0] } else { [1.0;4] };
                    self.hud.text(x+(width-8.0*label.len() as f32)*s/2.0, top+4.0*s, s, ink, &label);
                }
            } else if let Some(trends) = trends {
                self.hud.trends(trends, w, h);
            } else if let Some(text) = overlay {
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
        gpu.queue.present(frame);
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
