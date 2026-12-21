//! GPU 时间戳：逐 pass 测量显存侧的实际耗时。
//!
//! `render_ms` 只统计 CPU 编码命令的时间，看不出「剔除到底省了多少 GPU 时间」。
//! 这里用 timestamp query 在每个 pass 的首尾各写一个时间戳，回读后换算成毫秒。
//!
//! 回读是异步的：查询结果要等这一帧真正上屏后才可用，所以每帧只在上一帧
//! 读回完成时才重新采集，拿到的永远是「最近一次完成的一帧」，不会卡住渲染。
//! 驱动不支持时间戳时 `new` 返回 `None`，上层只是少几列数据。

use std::sync::mpsc::{self, Receiver, TryRecvError};

/// 分别计时的 pass 数量
pub const SPANS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum Span {
    Shadow = 0,
    Sky = 1,
    Main = 2,
    Post = 3,
    Hiz = 4,
    Hud = 5,
}

impl Span {
    pub const ALL: [Self; SPANS] = [
        Self::Shadow,
        Self::Sky,
        Self::Main,
        Self::Post,
        Self::Hiz,
        Self::Hud,
    ];

    /// CSV 列名（与 `metrics` 的 gpu_* 列一一对应）
    pub fn label(self) -> &'static str {
        match self {
            Self::Shadow => "shadow",
            Self::Sky => "sky",
            Self::Main => "main",
            Self::Post => "post",
            Self::Hiz => "hiz",
            Self::Hud => "hud",
        }
    }

    pub fn bit(self) -> u16 {
        1 << self as usize
    }

    fn queries(self) -> (u32, u32) {
        let start = self as u32 * 2;
        (start, start + 1)
    }
}

pub struct Timers {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    staging: wgpu::Buffer,
    /// 每 tick 多少纳秒
    period_ns: f32,
    pending: Option<Receiver<[f32; SPANS]>>,
    last: [f32; SPANS],
}

impl Timers {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, enabled: bool) -> Option<Self> {
        let needed =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
        if !enabled || !device.features().contains(needed) {
            return None;
        }
        let count = (SPANS * 2) as u32;
        let size = u64::from(count) * 8;
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            query_set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass-timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count,
            }),
            resolve: buffer(
                "timestamp-resolve",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            staging: buffer(
                "timestamp-readback",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            period_ns: queue.get_timestamp_period(),
            pending: None,
            last: [-1.0; SPANS],
        })
    }

    pub fn idle(&self) -> bool {
        self.pending.is_none()
    }

    /// 最近一次完成的一帧的耗时（毫秒）；-1 表示该 pass 本帧没有测量。
    pub fn last(&self) -> [f32; SPANS] {
        self.last
    }

    pub fn render_writes(&self, span: Span) -> wgpu::RenderPassTimestampWrites<'_> {
        let (beginning_of_pass_write_index, end_of_pass_write_index) = span.queries();
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(beginning_of_pass_write_index),
            end_of_pass_write_index: Some(end_of_pass_write_index),
        }
    }

    /// 地形与天空共享深度附件。将计时边界放在天空绘制前，避免为测量另开 pass。
    pub fn scene_writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(Span::Main.queries().0),
            end_of_pass_write_index: Some(Span::Sky.queries().1),
        }
    }

    pub fn begin_sky(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.write_timestamp(&self.query_set, Span::Main.queries().1);
        pass.write_timestamp(&self.query_set, Span::Sky.queries().0);
    }

    pub fn compute_writes(&self, span: Span) -> wgpu::ComputePassTimestampWrites<'_> {
        let (beginning_of_pass_write_index, end_of_pass_write_index) = span.queries();
        wgpu::ComputePassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(beginning_of_pass_write_index),
            end_of_pass_write_index: Some(end_of_pass_write_index),
        }
    }

    /// 多 pass 区间：第一段只写起点，最后一段只写终点。
    pub fn begin_writes(&self, span: Span) -> wgpu::RenderPassTimestampWrites<'_> {
        let (beginning_of_pass_write_index, _) = span.queries();
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(beginning_of_pass_write_index),
            end_of_pass_write_index: None,
        }
    }

    pub fn end_writes(&self, span: Span) -> wgpu::RenderPassTimestampWrites<'_> {
        let (_, end_of_pass_write_index) = span.queries();
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: None,
            end_of_pass_write_index: Some(end_of_pass_write_index),
        }
    }

    /// 把本帧写过的区间解析回内存并异步回读。`mask` 标记哪些 pass 真的记录了。
    pub fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder, mask: u16) {
        if mask == 0 {
            return;
        }
        encoder.resolve_query_set(&self.query_set, 0..(SPANS * 2) as u32, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.staging, 0, self.resolve.size());
        let staging = self.staging.clone();
        let period = self.period_ns;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        encoder.map_buffer_on_submit(&self.staging, wgpu::MapMode::Read, .., move |mapped| {
            if mapped.is_err() {
                let _ = tx.send([-1.0; SPANS]);
                return;
            }
            std::thread::spawn(move || {
                let mut out = [-1.0f32; SPANS];
                if let Ok(bytes) = staging.slice(..).get_mapped_range() {
                    let ticks: &[u64] = bytemuck::cast_slice(&bytes);
                    for span in Span::ALL {
                        let (a, b) = span.queries();
                        if mask & span.bit() != 0 {
                            // 计数器会回绕，用 wrapping_sub 求间隔
                            out[span as usize] =
                                ticks[b as usize].wrapping_sub(ticks[a as usize]) as f32 * period
                                    / 1e6;
                        }
                    }
                }
                staging.unmap();
                let _ = tx.send(out);
            });
        });
    }

    /// 每帧末尾调用一次，把已完成的结果收进 `last`。
    pub fn poll(&mut self) {
        let Some(rx) = &self.pending else {
            return;
        };
        match rx.try_recv() {
            Ok(values) => self.last = values,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.last = [-1.0; SPANS],
        }
        self.pending = None;
    }
}
