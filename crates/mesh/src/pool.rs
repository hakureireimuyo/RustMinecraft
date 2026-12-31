//! 设备无关的顶点/索引页范围和延迟回收。
use crate::Vertex;

pub const SHARED_VERTEX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
pub const SHARED_INDEX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
// Draws bind whole pages and address base_vertex in 12-byte units. A triangle
// no longer guarantees a multiple of four vertices at the next allocation.
pub const VERTEX_ALIGNMENT: u64 = 4 * size_of::<Vertex>() as u64;
pub const INDEX_ALIGNMENT: u64 = 16;
pub const SHARED_RETIRE_DELAY_FRAMES: u64 = 2;

/// 共享页池里的分配句柄：页号、页内范围与页代次。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolAlloc {
    pub page: u32,
    pub offset: u64,
    pub len: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoolStats {
    pub page_count: usize,
    pub page_size: u64,
    pub capacity_bytes: u64,
    pub used_bytes: u64,
    pub peak_used_bytes: u64,
    pub free_bytes: u64,
    pub fragmentation: f32,
    pub allocations: u64,
    pub retired_pending: usize,
}

impl PoolStats {
    pub fn byte_size(&self) -> u64 {
        self.capacity_bytes
    }
}

struct RangePage {
    generation: u64,
    capacity: u64,
    free: Vec<(u64, u64)>,
}

struct PendingRetire {
    frame: u64,
    alloc: PoolAlloc,
}

/// 纯 CPU 的页内范围分配器；异步延迟回收同一句柄。
pub struct RangePool {
    page_size: u64,
    alignment: u64,
    pages: Vec<RangePage>,
    pending_retire: Vec<PendingRetire>,
    next_generation: u64,
    used_bytes: u64,
    peak_used_bytes: u64,
    allocations: u64,
}

impl RangePool {
    pub fn new(page_size: u64, alignment: u64) -> Self {
        assert!(page_size > 0 && alignment > 0);
        Self {
            page_size,
            alignment,
            pages: Vec::new(),
            pending_retire: Vec::new(),
            next_generation: 1,
            used_bytes: 0,
            peak_used_bytes: 0,
            allocations: 0,
        }
    }

    fn align_up(value: u64, alignment: u64) -> u64 {
        value.div_ceil(alignment) * alignment
    }

    pub fn page_size(&self) -> u64 {
        self.page_size
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page_capacity(&self, index: usize) -> u64 {
        self.pages[index].capacity
    }

    /// 只裁剪连续空闲的尾页，保证在用网格的页号稳定。
    pub fn trim_empty_tail(&mut self) {
        while self
            .pages
            .last()
            .is_some_and(|page| page.free.as_slice() == [(0, page.capacity)])
        {
            self.pages.pop();
        }
    }

    pub fn alloc(&mut self, len: u64) -> Option<PoolAlloc> {
        self.alloc_bounded(len, self.page_size)
    }

    /// Keep normal pages small, but allow a single dense mesh to occupy a larger page.
    pub fn alloc_bounded(&mut self, len: u64, max_size: u64) -> Option<PoolAlloc> {
        if len == 0 || len > max_size {
            return None;
        }
        let size = Self::align_up(len, self.alignment);
        if size > max_size {
            return None;
        }
        let mut found = None;
        for (index, page) in self.pages.iter().enumerate() {
            let best = page
                .free
                .iter()
                .enumerate()
                .filter(|(_, range)| range.1 >= size)
                .min_by_key(|(_, range)| range.1)
                .map(|(free_index, _)| free_index);
            if let Some(free_index) = best {
                found = Some((index, free_index));
                break;
            }
        }
        if let Some((index, free_index)) = found {
            let page = &mut self.pages[index];
            let generation = page.generation;
            let (offset, range_len) = page.free[free_index];
            if range_len == size {
                page.free.remove(free_index);
            } else {
                page.free[free_index] = (offset + size, range_len - size);
            }
            self.used_bytes += size;
            self.peak_used_bytes = self.peak_used_bytes.max(self.used_bytes);
            self.allocations += 1;
            return Some(PoolAlloc {
                page: index as u32,
                offset,
                len: size,
                generation,
            });
        }
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        let mut free = Vec::new();
        let capacity = self.page_size.max(size);
        if capacity > size {
            free.push((size, capacity - size));
        }
        self.pages.push(RangePage {
            generation,
            capacity,
            free,
        });
        self.used_bytes += size;
        self.peak_used_bytes = self.peak_used_bytes.max(self.used_bytes);
        self.allocations += 1;
        Some(PoolAlloc {
            page: (self.pages.len() - 1) as u32,
            offset: 0,
            len: size,
            generation,
        })
    }

    pub fn free(&mut self, alloc: PoolAlloc) -> bool {
        let Some(page) = self.pages.get_mut(alloc.page as usize) else {
            return false;
        };
        if page.generation != alloc.generation || alloc.len == 0 {
            return false;
        }
        let Some(end) = alloc.offset.checked_add(alloc.len) else {
            return false;
        };
        let free = &mut page.free;
        let index = free.partition_point(|&(start, _)| start < alloc.offset);
        let left_end = free[..index].last().map(|&(start, len)| start + len);
        let right_start = free.get(index).map(|&(start, _)| start);
        if left_end.is_some_and(|left| left > alloc.offset)
            || end > right_start.unwrap_or(page.capacity)
        {
            return false;
        }
        match (left_end == Some(alloc.offset), right_start == Some(end)) {
            (true, true) => {
                let (_, right_len) = free.remove(index);
                free[index - 1].1 += alloc.len + right_len;
            }
            (true, false) => free[index - 1].1 += alloc.len,
            (false, true) => free[index] = (alloc.offset, alloc.len + free[index].1),
            (false, false) => free.insert(index, (alloc.offset, alloc.len)),
        }
        self.used_bytes -= alloc.len;
        true
    }

    pub fn release_after(&mut self, alloc: PoolAlloc, frame: u64) {
        self.pending_retire.push(PendingRetire { frame, alloc });
    }

    /// 已经退出发布表、仍占用范围的字节，包含在 used_bytes 中。
    pub fn retired_bytes(&self) -> u64 {
        self.pending_retire.iter().map(|p| p.alloc.len).sum()
    }

    pub fn reclaim(&mut self, current_frame: u64, delay_frames: u64) -> usize {
        let mut reclaimed = 0usize;
        let pending = std::mem::take(&mut self.pending_retire);
        let mut keep = Vec::with_capacity(pending.len());
        for pending in pending {
            if current_frame >= pending.frame.saturating_add(delay_frames) {
                if self.free(pending.alloc) {
                    reclaimed += 1;
                }
            } else {
                keep.push(pending);
            }
        }
        self.pending_retire = keep;
        reclaimed
    }

    pub fn stats(&self) -> PoolStats {
        let capacity_bytes = self.pages.iter().map(|page| page.capacity).sum::<u64>();
        let free_bytes = capacity_bytes.saturating_sub(self.used_bytes);
        let largest_free = self
            .pages
            .iter()
            .flat_map(|page| page.free.iter().map(|&(_, len)| len))
            .max()
            .unwrap_or(0);
        let fragmentation = if free_bytes == 0 {
            0.0
        } else {
            1.0 - largest_free as f32 / free_bytes as f32
        };
        PoolStats {
            page_count: self.pages.len(),
            page_size: self.page_size,
            capacity_bytes,
            used_bytes: self.used_bytes,
            peak_used_bytes: self.peak_used_bytes,
            free_bytes,
            fragmentation,
            allocations: self.allocations,
            retired_pending: self.pending_retire.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_triangle_and_quad_allocations_keep_whole_vertex_offsets() {
        let mut pool = RangePool::new(256, 48);
        let triangles = pool.alloc(6 * 12).unwrap();
        let cube = pool.alloc(4 * 12).unwrap();
        assert_eq!(cube.offset % 12, 0);
        assert!(pool.alloc_bounded(510, 512).is_none());
        let dense = pool.alloc_bounded(510, 1024).unwrap();
        assert_eq!(pool.page_capacity(1), 528);
        assert_eq!(pool.stats().capacity_bytes, 256 + 528);
        pool.release_after(dense, 10);
        pool.reclaim(12, 2);
        pool.trim_empty_tail();
        assert_eq!(pool.stats().capacity_bytes, 256);
        assert!(pool.free(triangles) && pool.free(cube));
    }

    #[test]
    fn split_ranges_stay_sorted_and_merge_on_both_sides() {
        let mut pool = RangePool::new(256, 16);
        let left = pool.alloc(96).unwrap();
        let middle = pool.alloc(64).unwrap();
        assert!(pool.free(left));
        let prefix = pool.alloc(32).unwrap();
        assert_eq!(prefix.offset, 0);
        assert!(pool.free(middle));
        assert!(!pool.free(middle));
        assert_eq!(pool.stats().used_bytes, 32);
        let merged = pool.alloc(224).unwrap();
        assert_eq!((merged.page, merged.offset), (0, 32));
        assert_eq!(pool.page_count(), 1);
    }

    #[test]
    fn trimming_waits_for_retirement_and_preserves_live_page_handles() {
        let mut pool = RangePool::new(256, 16);
        let first = pool.alloc(256).unwrap();
        let middle = pool.alloc(256).unwrap();
        let tail = pool.alloc(256).unwrap();
        assert!(pool.free(middle));
        pool.release_after(tail, 5);
        pool.reclaim(6, 2);
        pool.trim_empty_tail();
        assert_eq!(pool.page_count(), 3);
        pool.reclaim(7, 2);
        pool.trim_empty_tail();
        assert_eq!(pool.stats().capacity_bytes, 256);
        assert_eq!(pool.stats().peak_used_bytes, 768);
        let replacement = pool.alloc(256).unwrap();
        assert_eq!(replacement.page, middle.page);
        assert_ne!(replacement.generation, middle.generation);
        assert!(!pool.free(middle));
        assert_eq!(pool.stats().used_bytes, 512);
        assert!(pool.free(first));
        assert!(pool.free(replacement));
        pool.trim_empty_tail();
        assert_eq!(pool.page_count(), 0);
    }

    #[test]
    fn allocations_reuse_freed_ranges_and_coalesce() {
        let mut pool = RangePool::new(1024, 16);
        let a = pool.alloc(400).unwrap();
        let b = pool.alloc(400).unwrap();
        assert_eq!((a.offset, b.offset), (0, 400));
        assert_eq!(pool.stats().page_count, 1);
        assert_eq!(pool.stats().used_bytes, 800);
        pool.release_after(a, 1);
        pool.release_after(b, 1);
        assert_eq!(pool.stats().retired_pending, 2);
        assert_eq!(pool.reclaim(1, 2), 0);
        assert_eq!(pool.stats().used_bytes, 800);
        assert_eq!(pool.reclaim(3, 2), 2);
        assert_eq!(pool.stats().used_bytes, 0);
        assert_eq!(pool.stats().fragmentation, 0.0);
        let c = pool.alloc(1000).unwrap();
        assert_eq!(c.offset, 0);
        assert_eq!(c.len, 1008);
    }

    #[test]
    fn pools_grow_pages_and_track_fragmentation_peak() {
        let mut pool = RangePool::new(256, 16);
        let a = pool.alloc(200).unwrap();
        let b = pool.alloc(200).unwrap();
        assert_ne!(a.page, b.page);
        assert_eq!(pool.stats().page_count, 2);
        assert_eq!(pool.stats().peak_used_bytes, 416);
        pool.release_after(a, 0);
        pool.release_after(b, 0);
        pool.reclaim(2, 2);
        let c = pool.alloc(128).unwrap();
        assert_eq!(c.page, 0);
        assert_eq!(pool.stats().used_bytes, 128);
        assert_eq!(pool.stats().free_bytes, 384);
    }
}
