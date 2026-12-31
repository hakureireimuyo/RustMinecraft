//! 步长 1 的面与角点 AO 反向依赖。合批只改变任务大小，所有权始终按段。
use grid::coords::{ChunkPos, SectionPos};
use std::collections::BTreeSet;

/// 输入是一次已提交操作实际改变的全部格子。每轴只需取一格邻域两端的段号。
pub fn affected(cells: impl IntoIterator<Item = [i32; 3]>, height: usize) -> BTreeSet<SectionPos> {
    let mut sections = BTreeSet::new();
    for [x, y, z] in cells {
        if y < 0 || y as usize >= height {
            continue;
        }
        for nx in [x.saturating_sub(1), x.saturating_add(1)] {
            for ny in [(y - 1).max(0), y.saturating_add(1).min(height as i32 - 1)] {
                for nz in [z.saturating_sub(1), z.saturating_add(1)] {
                    sections.insert(SectionPos::from_block(nx, ny, nz, height).unwrap());
                }
            }
        }
    }
    sections
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    first: SectionPos,
    last_y: i32,
}

impl Band {
    pub fn single(pos: SectionPos) -> Self {
        Self {
            first: pos,
            last_y: pos.y,
        }
    }

    pub fn page(self) -> ChunkPos {
        ChunkPos::new(self.first.x, self.first.z)
    }

    pub fn sections(self) -> impl Iterator<Item = SectionPos> {
        (self.first.y..=self.last_y).map(move |y| SectionPos { y, ..self.first })
    }

    pub fn contains(self, pos: SectionPos) -> bool {
        pos.x == self.first.x
            && pos.z == self.first.z
            && (self.first.y..=self.last_y).contains(&pos.y)
    }

    pub(crate) fn range(self, height: usize) -> Option<crate::YRange> {
        let start = usize::try_from(self.first.checked_origin()?[1]).ok()?;
        let last = usize::try_from(self.last_y)
            .ok()?
            .checked_mul(crate::SECTION_HEIGHT)?;
        if last >= height {
            return None;
        }
        crate::YRange::new(start, (last + crate::SECTION_HEIGHT).min(height))
    }
}

/// SectionPos 的天然排序为 X/Y/Z。先按页聚集，避免另一列夹在两个连续段之间。
pub fn bands(dirty: &BTreeSet<SectionPos>) -> Vec<Band> {
    let mut ordered: Vec<_> = dirty.iter().copied().collect();
    ordered.sort_unstable_by_key(|s| (s.x, s.z, s.y));
    ordered
        .chunk_by(|a, b| a.x == b.x && a.z == b.z && a.y.checked_add(1) == Some(b.y))
        .map(|group| Band {
            first: group[0],
            last_y: group.last().unwrap().y,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_keep_gaps_and_do_not_mix_columns() {
        let dirty = BTreeSet::from([
            SectionPos::new(-1, 0, 1),
            SectionPos::new(-1, 0, 2),
            SectionPos::new(-1, 1, 1),
            SectionPos::new(-1, 3, 1),
        ]);
        let groups = bands(&dirty);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].range(17), crate::YRange::new(0, 17));
        assert_eq!(groups[0].range(16), None);
        assert_eq!(
            groups
                .into_iter()
                .flat_map(Band::sections)
                .collect::<BTreeSet<_>>(),
            dirty
        );
    }
    #[test]
    fn halo_clips_to_world_and_deduplicates_sparse_edits() {
        for (cell, count) in [
            ([8, 24, 8], 1),
            ([-1, 24, 8], 2),
            ([-1, 24, 0], 4),
            ([-1, 31, 0], 8),
            ([8, 0, 8], 1),
            ([8, 2047, 8], 1),
        ] {
            assert_eq!(affected([cell], 2048).len(), count);
        }
        let cells = [[-8, 24, 8], [-7, 25, 8], [56, 56, 56]];
        assert_eq!(
            affected(cells, 2048),
            BTreeSet::from([SectionPos::new(-1, 1, 0), SectionPos::new(3, 3, 3)])
        );
    }
}
