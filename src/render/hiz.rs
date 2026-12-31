//! Capture at most twice per second. Publish the last completed result while a readback is pending.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::camera::Camera;
use glam::{Mat4, Vec3};
pub(super) use visibility_core::hiz::Id;
use visibility_core::hiz::{Capture, Snapshot, TILE};

const CAPTURE_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Classification {
    snapshot: Snapshot,
    classify_ms: f32,
}

pub(super) struct HiZ {
    size: (u32, u32),
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    tiles: wgpu::Buffer,
    staging: wgpu::Buffer,
    next: Instant,
    pending: Option<Receiver<Result<Classification, String>>>,
    ready: Classification,
}

impl HiZ {
    pub fn new(device: &wgpu::Device, depth: &wgpu::TextureView, size: (u32, u32)) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Hi-Z tile reduction"),
            source: super::pipeline::scene_shader(include_str!("../../shaders/hiz.wgsl")),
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
            ready: Classification::default(),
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
        &self.ready.snapshot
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
        geometry_generation: u64,
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
        candidates: Vec<(Id, Vec3, Vec3)>,
    ) {
        let (w, h) = self.size;
        let capture = Capture::new(camera, self.size, vp, eye, geometry_generation);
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
                let _ = tx.send(data.and_then(|data| {
                    let started = Instant::now();
                    let snapshot = capture.classify(data, candidates)?;
                    Ok(Classification {
                        snapshot,
                        classify_ms: started.elapsed().as_secs_f32() * 1000.0,
                    })
                }));
            });
        });
    }
}

#[cfg(test)]
mod tests;
