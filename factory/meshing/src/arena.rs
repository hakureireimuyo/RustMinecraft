//! 用与游戏相同的 CPU 分配器模拟顶点与索引的驻留。保留实际几何供逐帧核对。
use crate::{
    check::{self, Surface},
    measure::Packet,
};
use grid::coords::SectionPos;
use mesh::{
    Vertex,
    layout::{Layout, Plan, SectionSource},
    pool::{
        INDEX_ALIGNMENT, PoolAlloc, RangePool, SHARED_INDEX_PAGE_BYTES, SHARED_RETIRE_DELAY_FRAMES,
        SHARED_VERTEX_PAGE_BYTES, VERTEX_ALIGNMENT,
    },
};

pub struct Resident {
    packet: Packet,
    ranges: Option<[PoolAlloc; 2]>,
}

impl SectionSource for Resident {
    fn owners(&self) -> impl Iterator<Item = SectionPos> {
        self.packet
            .packed
            .parts
            .iter()
            .filter(|p| p.passes.iter().any(|r| !r.is_empty()))
            .map(|p| p.owner)
    }
}

pub struct Arena {
    pub vertices: RangePool,
    pub indices: RangePool,
    pub writes: usize,
    pub bytes: usize,
    pub peak: u64,
    pub fail_on_write: Option<usize>,
}

impl Arena {
    pub fn new() -> Self {
        Self {
            vertices: RangePool::new(SHARED_VERTEX_PAGE_BYTES, VERTEX_ALIGNMENT),
            indices: RangePool::new(SHARED_INDEX_PAGE_BYTES, INDEX_ALIGNMENT),
            writes: 0,
            bytes: 0,
            peak: 0,
            fail_on_write: None,
        }
    }

    pub fn used(&self) -> u64 {
        self.vertices.stats().used_bytes + self.indices.stats().used_bytes
    }

    pub fn retired(&self) -> u64 {
        self.vertices.retired_bytes() + self.indices.retired_bytes()
    }

    pub fn reclaim(&mut self, frame: u64) {
        for pool in [&mut self.vertices, &mut self.indices] {
            pool.reclaim(frame, SHARED_RETIRE_DELAY_FRAMES);
            pool.trim_empty_tail();
        }
    }

    pub fn retire(&mut self, items: impl IntoIterator<Item = Resident>, frame: u64) {
        for item in items {
            if let Some([v, i]) = item.ranges {
                self.vertices.release_after(v, frame);
                self.indices.release_after(i, frame);
            }
        }
    }

    pub fn reserve(&mut self, packet: Packet) -> Option<Resident> {
        if packet.bytes() == 0 {
            return Some(Resident {
                packet,
                ranges: None,
            });
        }
        let v = self
            .vertices
            .alloc((packet.vertices.len() * size_of::<Vertex>()) as u64)?;
        // 在一对分配之间注入失败，同时覆盖本包部分分配与本批前序分配的回滚。
        let index = if self.fail_on_write == Some(self.writes) {
            self.fail_on_write = None;
            None
        } else {
            self.indices
                .alloc((packet.packed.indices.len() * size_of::<u32>()) as u64)
        };
        let Some(i) = index else {
            assert!(self.vertices.free(v));
            return None;
        };
        self.writes += 1;
        self.bytes += packet.bytes();
        self.peak = self.peak.max(self.used());
        Some(Resident {
            packet,
            ranges: Some([v, i]),
        })
    }

    pub fn submit(
        &mut self,
        layout: &mut Layout<Resident>,
        plan: &Plan,
        packets: Vec<Packet>,
        frame: u64,
    ) -> bool {
        if !layout.current(plan) {
            return false;
        }
        let mut ready = Vec::new();
        for packet in packets {
            let Some(item) = self.reserve(packet) else {
                self.retire(ready, frame);
                return false;
            };
            ready.push(item);
        }
        let result = layout.publish(plan, ready);
        let accepted = result.is_ok();
        self.retire(result.unwrap_or_else(|rejected| rejected), frame);
        accepted
    }
}

pub fn observed(layout: &Layout<Resident>) -> Surface {
    let mut surface = Surface::new();
    for (item, visible) in layout.live() {
        check::insert(&mut surface, &item.packet, |s| visible.contains(&s));
    }
    surface
}

/// 一个分配内，同通道且索引地址连续的可见段可以合并。忽略相机剔除和透明排序。
#[derive(Default)]
pub struct Usage {
    pub ranges: usize,
    pub passes: usize,
    pub live: u64,
    pub hidden: usize,
    pub padding: u64,
}

pub fn usage(layout: &Layout<Resident>) -> Usage {
    let mut stats = Usage::default();
    let mut active = [false; 3];
    for (item, visible) in layout.live() {
        let Some([v, i]) = item.ranges else { continue };
        let packet = &item.packet;
        stats.live += v.len + i.len;
        stats.padding += v.len + i.len - packet.bytes() as u64;
        // 按索引标记真正可达的顶点，独立计量失去引用的几何和分配对齐填充。
        let mut referenced = vec![false; packet.vertices.len()];
        let mut count = 0;
        for (pass, used) in active.iter_mut().enumerate() {
            let mut end = None;
            for part in &packet.packed.parts {
                let range = &part.passes[pass];
                if !visible.contains(&part.owner) || range.is_empty() {
                    continue;
                }
                *used = true;
                stats.ranges += usize::from(end != Some(range.start));
                end = Some(range.end);
                let indices = &packet.packed.indices[range.start as usize..range.end as usize];
                count += indices.len();
                for &index in indices {
                    referenced[index as usize] = true;
                }
            }
        }
        stats.hidden += (packet.packed.indices.len() - count) * size_of::<u32>()
            + referenced.into_iter().filter(|&used| !used).count() * size_of::<Vertex>();
    }
    stats.passes = active.into_iter().filter(|&used| used).count();
    stats
}
