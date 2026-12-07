//! Capture at most twice per second; draw with the last completed visibility set meanwhile.
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::camera::Camera;
use glam::{Mat4, Vec2, Vec3};

type Id = [i32; 3];
const TILE: u32 = 8;
const CAPTURE_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub(super) struct Prediction {
    pixel_delta: Vec2,
    forward: f32,
    znear: f32,
    zfar: f32,
}

impl Prediction {
    pub fn new(vp: Mat4, velocity: Vec3, (w, h): (u32, u32), camera: &Camera) -> Option<Self> {
        if velocity == Vec3::ZERO {
            return None;
        }
        let d = vp * (velocity * CAPTURE_INTERVAL.as_secs_f32()).extend(0.0);
        Some(Self {
            pixel_delta: Vec2::new((d.x + d.w) * w as f32, (d.w - d.y) * h as f32) * 0.5,
            forward: d.w,
            znear: camera.znear,
            zfar: camera.zfar,
        })
    }

    fn blocker_distance(self, depth: f32) -> f32 {
        self.znear / (1.0 - depth * (1.0 - self.znear / self.zfar))
    }
}

pub(super) struct HiZ {
    size: (u32, u32),
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    tiles: wgpu::Buffer,
    staging: wgpu::Buffer,
    next: Instant,
    pending: Option<Receiver<Result<HashSet<Id>, String>>>,
    ready: HashSet<Id>,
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
            ready: HashSet::new(),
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

    pub fn hidden(&self) -> &HashSet<Id> {
        &self.ready
    }

    pub fn capture(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        vp: Mat4,
        motion: Option<Prediction>,
        candidates: Vec<(Id, Vec3, Vec3)>,
    ) {
        let (w, h) = self.size;
        let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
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
                    let levels = pyramid(tw, th, data);
                    candidates
                        .into_iter()
                        .filter_map(|(id, min, max)| {
                            occluded(&levels, (w, h), vp, min, max, motion).then_some(id)
                        })
                        .collect()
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

fn occluded(
    levels: &[Level],
    (w, h): (u32, u32),
    vp: Mat4,
    min: Vec3,
    max: Vec3,
    motion: Option<Prediction>,
) -> bool {
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = -lo;
    let mut near = 1.0_f32;
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                let clip = vp * Vec3::new(x, y, z).extend(1.0);
                if !clip.is_finite() || clip.w <= 0.0 || clip.z <= 0.0 {
                    return false;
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
    let (mut left, mut right) = (lo, hi);
    let mut used_depth = f32::INFINITY;
    for _ in 0..3 {
        if motion.is_some()
            && (left.min_element() < 0.0 || right.x >= w as f32 || right.y >= h as f32)
        {
            return false;
        }
        let [nearest, farthest] = depth_range(levels, (w, h), left, right);
        if farthest + 1e-6 >= near {
            return false;
        }
        let Some(m) = motion else {
            return true;
        };
        let distance = m.blocker_distance(nearest);
        if distance <= m.forward + m.znear {
            return false;
        }
        if distance >= used_depth {
            return true;
        }
        used_depth = distance;
        // In capture pixels, the future sightline to pixel p can move toward
        // (pixel_delta - p * forward) / blocker_distance. Sweep the whole interval,
        // not just the endpoint; nearer blockers in the expanded region need a wider sweep.
        let a = (m.pixel_delta - lo * m.forward) / distance;
        let b = (m.pixel_delta - hi * m.forward) / distance;
        left = lo + Vec2::ZERO.min(a.min(b));
        right = hi + Vec2::ZERO.max(a.max(b));
    }
    false
}

fn depth_range(levels: &[Level], (w, h): (u32, u32), lo: Vec2, hi: Vec2) -> [f32; 2] {
    let tile = |p: Vec2| {
        [
            (p.x as u32).min(w - 1) / TILE,
            (p.y as u32).min(h - 1) / TILE,
        ]
    };
    let [x0, y0] = tile(lo);
    let [x1, y1] = tile(hi);
    let mip = (x1 - x0 + 1).max(y1 - y0 + 1).ilog2() as usize;
    let (stride, depth) = &levels[mip];
    let mut range = [1.0_f32, 0.0_f32];
    for y in y0 >> mip..=y1 >> mip {
        for x in x0 >> mip..=x1 >> mip {
            let [near, far] = depth[(y * stride + x) as usize];
            range = [range[0].min(near), range[1].max(far)];
        }
    }
    range
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_second_strafe_reserves_sections_that_can_round_a_wall() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.fov_y = std::f32::consts::FRAC_PI_2;
        let vp = camera.view_proj(1.0);
        let wall = vp.project_point3(-Vec3::Z * 8.0).z;
        let mut tiles = vec![[wall; 2]; 32 * 32];
        for row in tiles.chunks_exact_mut(32) {
            row[18..].fill([1.0; 2]);
        }
        let levels = pyramid(32, 32, tiles);
        let hidden = |velocity| {
            occluded(
                &levels,
                (256, 256),
                vp,
                Vec3::new(-7.5, -1.0, -33.0),
                Vec3::new(-6.0, 1.0, -32.0),
                Prediction::new(vp, velocity, (256, 256), &camera),
            )
        };
        assert!(hidden(Vec3::ZERO));
        assert!(hidden(Vec3::X * 2.0));
        assert!(!hidden(Vec3::X * 8.0));
        assert!(hidden(-Vec3::X * 8.0));
        assert!(!hidden(-Vec3::Z * 24.0));
    }

    #[test]
    fn stacked_sections_can_have_different_visibility() {
        let mut tiles = vec![[0.25; 2]; 9 * 9];
        tiles[..9 * 4].fill([1.0; 2]);
        let levels = pyramid(9, 9, tiles);
        let check = |y, z| {
            occluded(
                &levels,
                (65, 65),
                Mat4::IDENTITY,
                Vec3::new(-0.2, y, z),
                Vec3::new(0.2, y + 0.4, 0.9),
                None,
            )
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
            None,
            vec![
                (
                    [0, 0, 0],
                    Vec3::new(-8.0, -8.0, -80.0),
                    Vec3::new(8.0, 8.0, -64.0),
                ),
                (
                    [0, 16, 0],
                    Vec3::new(-8.0, -8.0, -24.0),
                    Vec3::new(8.0, 8.0, -8.0),
                ),
                (
                    [64, 0, 0],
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
        assert_eq!(hiz.hidden(), &HashSet::from([[0, 0, 0], [64, 0, 0]]));
        assert!(hiz.prepare(hiz.next));
    }
}
