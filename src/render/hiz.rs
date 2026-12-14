//! Capture at most twice per second; draw with the last completed visibility set meanwhile.
//! Test a padded sight cone per section; reuse each result only within its capture-eye radius.
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::camera::Camera;
use glam::{Mat4, Vec2, Vec3};

pub(super) type Id = [[i32; 3]; 2];
const TILE: u32 = 8;
const CAPTURE_INTERVAL: Duration = Duration::from_millis(500);
const CONE_HALF_ANGLE_DEGREES: f32 = 3.0;

#[derive(Clone, Copy)]
pub(super) struct SightCone {
    focal_px: f32,
    tan_half_angle: f32,
    znear: f32,
    zfar: f32,
}

impl SightCone {
    pub fn new(camera: &Camera, height: u32) -> Self {
        Self {
            focal_px: height as f32 * 0.5 / (camera.fov_y * 0.5).tan(),
            tan_half_angle: CONE_HALF_ANGLE_DEGREES.to_radians().tan(),
            znear: camera.znear,
            zfar: camera.zfar,
        }
    }

    fn blocker_distance(self, depth: f32) -> f32 {
        self.znear / (1.0 - depth * (1.0 - self.znear / self.zfar))
    }
}

#[derive(Default)]
pub(super) struct Snapshot {
    eye: Vec3,
    radii_squared: HashMap<Id, f32>,
    /// 后台线程完成一次判定的耗时
    classify_ms: f32,
}

impl Snapshot {
    pub fn displacement_squared(&self, eye: Vec3) -> f32 {
        self.eye.distance_squared(eye)
    }

    pub fn hides(&self, id: &Id, displacement_squared: f32) -> bool {
        self.radii_squared
            .get(id)
            .is_some_and(|&r2| displacement_squared <= r2)
    }
}

pub(super) struct HiZ {
    size: (u32, u32),
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    tiles: wgpu::Buffer,
    staging: wgpu::Buffer,
    next: Instant,
    pending: Option<Receiver<Result<Snapshot, String>>>,
    ready: Snapshot,
}

impl HiZ {
    pub fn new(device: &wgpu::Device, depth: &wgpu::TextureView, size: (u32, u32)) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Hi-Z tile reduction"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/hiz.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Hi-Z tile reduction"),
            layout: None,
            module: &module,
            entry_point: Some("reduce"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 8 * u64::from(size.0.div_ceil(TILE)) * u64::from(size.1.div_ceil(TILE)),
                usage,
                mapped_at_creation: false,
            })
        };
        let tiles = buffer(
            "Hi-Z tiles",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let staging = buffer(
            "Hi-Z readback",
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Hi-Z inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: tiles.as_entire_binding(),
                },
            ],
        });
        Self {
            size,
            pipeline,
            bindings,
            tiles,
            staging,
            next: Instant::now(),
            pending: None,
            ready: Snapshot::default(),
        }
    }

    pub fn prepare(&mut self, now: Instant) -> bool {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(snapshot)) => self.ready = snapshot,
                Ok(Err(e)) => log::warn!("Hi-Z readback: {e}"),
                Err(TryRecvError::Disconnected) => log::warn!("Hi-Z worker disconnected"),
                Err(TryRecvError::Empty) => return false,
            }
            self.pending = None;
        }
        now >= self.next
    }

    pub fn hidden(&self) -> &Snapshot {
        &self.ready
    }

    /// 上一次回读是否已完成（可以安全地再次写入暂存缓冲）
    pub fn idle(&self) -> bool {
        self.pending.is_none()
    }

    /// 最近一次完成的后台判定耗时（毫秒）
    pub fn last_ms(&self) -> f32 {
        self.ready.classify_ms
    }

    pub fn capture(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        vp: Mat4,
        camera: &Camera,
        eye: Vec3,
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
        candidates: Vec<(Id, Vec3, Vec3)>,
    ) {
        let (w, h) = self.size;
        let cone = SightCone::new(camera, h);
        let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hiz-reduce-pass"),
                timestamp_writes,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.dispatch_workgroups(tw.div_ceil(8), th.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&self.tiles, 0, &self.staging, 0, self.tiles.size());
        let staging = self.staging.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.next = Instant::now() + CAPTURE_INTERVAL;
        encoder.map_buffer_on_submit(&self.staging, wgpu::MapMode::Read, .., move |mapped| {
            if let Err(e) = mapped {
                let _ = tx.send(Err(e.to_string()));
                return;
            }
            std::thread::spawn(move || {
                let data = staging
                    .slice(..)
                    .get_mapped_range()
                    .map(|bytes| bytemuck::cast_slice::<u8, [f32; 2]>(&bytes).to_vec())
                    .map_err(|e| e.to_string());
                staging.unmap();
                let _ = tx.send(data.map(|data| {
                    let started = Instant::now();
                    let levels = pyramid(tw, th, data);
                    let radii_squared = candidates
                        .into_iter()
                        .filter_map(|(id, min, max)| {
                            hidden_radius_squared(&levels, (w, h), vp, min, max, cone)
                                .map(|r2| (id, r2))
                        })
                        .collect();
                    let classify_ms = started.elapsed().as_secs_f32() * 1000.0;
                    Snapshot { eye, radii_squared, classify_ms }
                }));
            });
        });
    }
}

type Level = (u32, Vec<[f32; 2]>);

fn pyramid(mut w: u32, mut h: u32, tiles: Vec<[f32; 2]>) -> Vec<Level> {
    let mut levels = vec![(w, tiles)];
    while w > 1 || h > 1 {
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        let prev = &levels.last().unwrap().1;
        let mut next = vec![[1.0_f32, 0.0_f32]; (nw * nh) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = &mut next[(y / 2 * nw + x / 2) as usize];
                let [near, far] = prev[(y * w + x) as usize];
                v[0] = v[0].min(near);
                v[1] = v[1].max(far);
            }
        }
        levels.push((nw, next));
        (w, h) = (nw, nh);
    }
    levels
}

fn hidden_radius_squared(
    levels: &[Level],
    (w, h): (u32, u32),
    vp: Mat4,
    min: Vec3,
    max: Vec3,
    cone: SightCone,
) -> Option<f32> {
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = -lo;
    let mut near = 1.0_f32;
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                let clip = vp * Vec3::new(x, y, z).extend(1.0);
                if !clip.is_finite() || clip.w <= 0.0 || clip.z <= 0.0 {
                    return None;
                }
                let ndc = clip.truncate() / clip.w;
                let pixel =
                    Vec2::new(ndc.x + 1.0, 1.0 - ndc.y) * Vec2::new(w as f32, h as f32) * 0.5;
                lo = lo.min(pixel);
                hi = hi.max(pixel);
                near = near.min(ndc.z);
            }
        }
    }
    lo -= Vec2::ONE;
    hi += Vec2::ONE;
    let center = Vec2::new(w as f32, h as f32) * 0.5;
    let slope = (lo - center).abs().max((hi - center).abs()) / cone.focal_px;
    // In unit-depth view space a cone ray is (sx, sy, 1) + delta,
    // |delta| <= length(ray) * tan(angle). Bound its perspective divide on both axes.
    let k = (1.0 + slope.length_squared()).sqrt() * cone.tan_half_angle;
    // The section itself must fit in the capture; never clamp unobserved geometry.
    if lo.min_element() < 0.0 || hi.x >= w as f32 || hi.y >= h as f32 {
        return None;
    }
    let scale = (Vec2::ONE + slope) * cone.focal_px;
    let edge = lo.min(Vec2::new((w - 1) as f32, (h - 1) as f32) - hi);
    let edge_spread = (edge / scale).min_element().max(0.0);
    let spread = if k < 1.0 {
        (k / (1.0 - k)).min(edge_spread)
    } else {
        edge_spread
    };

    // A hole in the cone margin limits reuse, not visibility at the capture eye.
    // Test the footprint first so actually visible sections only cost one query.
    let exact = blocker_depth(levels, (w, h), lo, hi, near)?;
    let mut best = 0.0_f32;
    for s in [spread, spread * 0.5] {
        if s == 0.0 {
            break;
        }
        let pad = scale * s;
        if let Some(nearest) = blocker_depth(levels, (w, h), lo - pad, hi + pad, near) {
            let d = cone.blocker_distance(nearest);
            best = (s * d).min(d - cone.znear).max(0.0);
            break;
        }
    }
    // Even the exact query includes the whole outermost tiles. Credit only the
    // padding actually sampled, never extending it past the capture viewport.
    let tile = TILE as f32;
    let slack = (lo - (lo / tile).floor() * tile)
        .min(((hi / tile).floor() + Vec2::ONE) * tile - hi - Vec2::ONE);
    let s = (slack / scale).min_element().clamp(0.0, spread);
    let d = cone.blocker_distance(exact);
    let radius = best.max((s * d).min(d - cone.znear));
    Some(radius * radius)
}

fn blocker_depth(
    levels: &[Level],
    (w, h): (u32, u32),
    lo: Vec2,
    hi: Vec2,
    target: f32,
) -> Option<f32> {
    let tile = |p: Vec2| {
        [
            (p.x as u32).min(w - 1) / TILE,
            (p.y as u32).min(h - 1) / TILE,
        ]
    };
    let [x0, y0] = tile(lo);
    let [x1, y1] = tile(hi);
    let mip = (x1 - x0 + 1).max(y1 - y0 + 1).ilog2() as usize;
    // A far sample outside the query (e.g. through a cave opening) is not evidence
    // of visibility. Descend only ambiguous boundary nodes, down to the captured tiles.
    fn visit(
        levels: &[Level],
        mip: usize,
        x: u32,
        y: u32,
        rect: [u32; 4],
        target: f32,
    ) -> Option<f32> {
        let [x0, y0, x1, y1] = rect;
        let (stride, depth) = &levels[mip];
        let [near, far] = depth[(y * stride + x) as usize];
        if far + 1e-6 < target {
            return Some(near);
        }
        if mip == 0
            || ((x << mip) >= x0
                && (y << mip) >= y0
                && (((x + 1) << mip) - 1) <= x1
                && (((y + 1) << mip) - 1) <= y1)
        {
            return None;
        }
        let child = mip - 1;
        let mut nearest = 1.0_f32;
        for cy in (y * 2).max(y0 >> child)..=(y * 2 + 1).min(y1 >> child) {
            for cx in (x * 2).max(x0 >> child)..=(x * 2 + 1).min(x1 >> child) {
                nearest = nearest.min(visit(levels, child, cx, cy, rect, target)?);
            }
        }
        Some(nearest)
    }
    let mut nearest = 1.0_f32;
    for y in y0 >> mip..=y1 >> mip {
        for x in x0 >> mip..=x1 >> mip {
            nearest = nearest.min(visit(levels, mip, x, y, [x0, y0, x1, y1], target)?);
        }
    }
    Some(nearest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "release-mode Hi-Z classification benchmark"]
    fn classification_benchmark() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let size = (1280, 720);
        let vp = camera.view_proj(1280.0 / 720.0);
        let tiles = (0..160 * 90)
            .map(|i| {
                let depth = if (i % 160) / 21 % 3 == 1 && i / 160 < 65 {
                    1.0
                } else {
                    vp.project_point3(-Vec3::Z * (8 + i / 160 / 20 * 8) as f32)
                        .z
                };
                [depth; 2]
            })
            .collect();
        let levels = pyramid(160, 90, tiles);
        let boxes: Vec<_> = (0..4096)
            .map(|i| {
                let z = (30 + (i * 67) % 400) as f32;
                let p = Vec3::new(
                    ((i % 64) as f32 / 32.0 - 1.0) * z,
                    ((i / 64) as f32 / 48.0 - 0.66) * z,
                    -z,
                );
                (p, p + Vec3::splat(4.0))
            })
            .collect();
        let cone = SightCone::new(&camera, size.1);
        let mut times = [0.0; 21];
        let mut hidden = 0;
        for time in &mut times {
            let start = Instant::now();
            hidden = std::hint::black_box(&boxes)
                .iter()
                .filter(|&&(lo, hi)| {
                    hidden_radius_squared(&levels, size, vp, lo, hi, cone).is_some()
                })
                .count();
            std::hint::black_box(hidden);
            *time = start.elapsed().as_secs_f64() * 1000.0;
        }
        times.sort_by(f64::total_cmp);
        println!("4096 sections, median {:.3} ms, {hidden} hidden", times[10]);
    }

    #[test]
    fn jump_and_descent_reserve_openings_on_both_sides_of_the_sightline() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.fov_y = std::f32::consts::FRAC_PI_2;
        let vp = camera.view_proj(1.0);
        let wall = vp.project_point3(-Vec3::Z * 8.0).z;
        let cone = SightCone::new(&camera, 256);
        let classify = |tiles, cone| {
            hidden_radius_squared(
                &pyramid(32, 32, tiles),
                (256, 256),
                vp,
                Vec3::new(-0.2, -0.2, -33.0),
                Vec3::new(0.2, 0.2, -32.0),
                cone,
            )
        };
        let r2 = classify(vec![[wall; 2]; 32 * 32], cone).unwrap();
        let id = [[0; 3]; 2];
        for row in [14, 17] {
            let mut tiles = vec![[wall; 2]; 32 * 32];
            tiles[row * 32..(row + 1) * 32].fill([1.0; 2]);
            let edge_r2 = classify(tiles, cone).expect("the cave floor itself is behind the wall");
            assert!(edge_r2 < r2);
            let snapshot = Snapshot {
                eye: Vec3::ZERO,
                radii_squared: HashMap::from([(id, edge_r2)]),
                classify_ms: 0.0,
            };
            assert!(snapshot.hides(&id, 0.0));
            for y in [-1.3, 1.3] {
                assert!(!snapshot.hides(&id, snapshot.displacement_squared(Vec3::Y * y)));
            }
        }
        let snapshot = Snapshot {
            eye: Vec3::ZERO,
            radii_squared: HashMap::from([(id, r2)]),
            classify_ms: 0.0,
        };
        for axis in [Vec3::Y, -Vec3::Y, Vec3::X, Vec3::Z] {
            assert!(snapshot.hides(&id, snapshot.displacement_squared(axis * 0.1)));
            assert!(!snapshot.hides(&id, snapshot.displacement_squared(axis * 1.3)));
        }
    }

    #[test]
    fn cave_opening_only_exposes_sections_whose_tiles_overlap_it() {
        let mut tiles = vec![[0.25; 2]; 17 * 11];
        for row in tiles.chunks_exact_mut(17) {
            row[12..].fill([1.0; 2]);
        }
        let levels = pyramid(17, 11, tiles);
        let check = |x| {
            hidden_radius_squared(
                &levels,
                (136, 88),
                Mat4::IDENTITY,
                Vec3::new(-0.4, -0.5, 0.6),
                Vec3::new(x, 0.5, 0.7),
                SightCone::new(&Camera::default(), 88),
            )
            .is_some()
        };
        assert!(check(0.35));
        assert!(!check(0.45));
    }

    #[test]
    fn stacked_sections_can_have_different_visibility() {
        let mut tiles = vec![[0.25; 2]; 9 * 9];
        tiles[..9 * 4].fill([1.0; 2]);
        let levels = pyramid(9, 9, tiles);
        let check = |y, z| {
            hidden_radius_squared(
                &levels,
                (65, 65),
                Mat4::IDENTITY,
                Vec3::new(-0.2, y, z),
                Vec3::new(0.2, y + 0.4, 0.9),
                SightCone {
                    tan_half_angle: 0.0,
                    ..SightCone::new(&Camera::default(), 65)
                },
            )
            .is_some()
        };
        assert!(check(-0.8, 0.5));
        assert!(!check(0.4, 0.5));
        assert!(!check(-0.8, 0.25));
        assert!(!check(-0.8, -0.1));
    }

    #[test]
    #[ignore = "requires a compute-capable GPU adapter"]
    fn gpu_depth_capture_returns_visibility_without_a_window() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let size = (65, 49);
        let depth = super::super::create_depth_view(&device, size.0, size.1);
        let mut hiz = HiZ::new(&device, &depth, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        let camera = crate::camera::Camera::new(Vec3::ZERO, 0.0, 0.0);
        let projection = camera.projection(size.0 as f32 / size.1 as f32);
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(projection.project_point3(-Vec3::Z * 32.0).z),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
        let start = Instant::now();
        assert!(hiz.prepare(start));
        hiz.capture(
            &mut encoder,
            projection,
            &camera,
            Vec3::ZERO,
            None,
            vec![
                (
                    [[-8, -8, -80], [8, 8, -64]],
                    Vec3::new(-8.0, -8.0, -80.0),
                    Vec3::new(8.0, 8.0, -64.0),
                ),
                (
                    [[-8, -8, -24], [8, 8, -8]],
                    Vec3::new(-8.0, -8.0, -24.0),
                    Vec3::new(8.0, 8.0, -8.0),
                ),
                (
                    [[48, -8, -80], [64, 8, -64]],
                    Vec3::new(48.0, -8.0, -80.0),
                    Vec3::new(64.0, 8.0, -64.0),
                ),
            ],
        );
        // Even after the next deadline, an unfinished capture is never duplicated.
        assert!(hiz.next >= start + Duration::from_millis(500));
        assert!(!hiz.prepare(hiz.next));
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let timeout = Instant::now() + Duration::from_secs(5);
        while hiz.pending.is_some() {
            assert!(Instant::now() < timeout);
            assert!(!hiz.prepare(hiz.next - Duration::from_millis(1)));
            std::thread::yield_now();
        }
        assert!(hiz.hidden().hides(&[[-8, -8, -80], [8, 8, -64]], 0.0));
        assert_eq!(hiz.hidden().radii_squared.len(), 1);
        assert!(hiz.prepare(hiz.next));
    }
}
