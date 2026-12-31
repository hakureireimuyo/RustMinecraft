//! 玩家移动前后的圆形生成页范围。整数行区间按 Z、X 顺序输出，宿主决定何时加载或释放。
use grid::coords::{ChunkPos, GENERATION_PAGE_X};

const PAGE: i32 = GENERATION_PAGE_X as i32;
const FULL_MARGIN_BLOCKS: i32 = 4 * PAGE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PageDisk {
    limit_sq: i64,
}

impl PageDisk {
    pub fn loading(load_blocks: i32) -> Self {
        Self::new(load_blocks.saturating_add(PAGE))
    }

    pub fn full(detail_blocks: i32) -> Self {
        Self::new(detail_blocks.saturating_add(FULL_MARGIN_BLOCKS))
    }

    fn new(radius_blocks: i32) -> Self {
        Self {
            limit_sq: i64::from(radius_blocks).pow(2) / i64::from(PAGE).pow(2),
        }
    }

    fn row(self, center: ChunkPos, z: i32) -> Option<(i64, i64)> {
        let dz = i64::from(z) - i64::from(center.z);
        let remaining = self.limit_sq - dz.saturating_mul(dz);
        let rx = remaining.checked_isqrt()?;
        Some((i64::from(center.x) - rx, i64::from(center.x) + rx))
    }

    pub fn contains(self, center: ChunkPos, pos: ChunkPos) -> bool {
        let dx = i64::from(pos.x) - i64::from(center.x);
        let dz = i64::from(pos.z) - i64::from(center.z);
        dx.saturating_mul(dx).saturating_add(dz.saturating_mul(dz)) <= self.limit_sq
    }

    /// 预生成先处理离中心最近的方环，同一环按 Z、X 排序。
    pub fn visit_rings(self, center: ChunkPos, mut visit: impl FnMut(ChunkPos)) {
        for ring in 0..=self.limit_sq.isqrt() as i32 {
            for dz in -ring..=ring {
                let Some(z) = center.z.checked_add(dz) else {
                    continue;
                };
                // 上下边遍历整行，中间行只取两端。
                let stride = if dz.abs() == ring { 1 } else { 2 * ring };
                for dx in (-ring..=ring).step_by(stride as usize) {
                    let Some(x) = center.x.checked_add(dx) else {
                        continue;
                    };
                    let pos = ChunkPos::new(x, z);
                    if self.contains(center, pos) {
                        visit(pos);
                    }
                }
            }
        }
    }

    /// previous 为 None 时枚举完整圆盘，否则只枚举相对旧中心新进入的页。
    pub fn visit_new(
        self,
        center: ChunkPos,
        previous: Option<ChunkPos>,
        mut visit: impl FnMut(ChunkPos),
    ) {
        let rows = self.limit_sq.isqrt() as i32;
        for z in center.z.saturating_sub(rows)..=center.z.saturating_add(rows) {
            let Some(range) = self.row(center, z) else {
                continue;
            };
            let old = previous.and_then(|pos| self.row(pos, z));
            interval_difference(range, old, |x| {
                if let Ok(x) = i32::try_from(x) {
                    visit(ChunkPos::new(x, z));
                }
            });
        }
    }
}

fn interval_difference(a: (i64, i64), b: Option<(i64, i64)>, mut visit: impl FnMut(i64)) {
    let Some((blo, bhi)) = b else {
        for x in a.0..=a.1 {
            visit(x);
        }
        return;
    };
    if blo > a.0 {
        for x in a.0..=a.1.min(blo - 1) {
            visit(x);
        }
    }
    if bhi < a.1 {
        for x in a.0.max(bhi + 1)..=a.1 {
            visit(x);
        }
    }
}
