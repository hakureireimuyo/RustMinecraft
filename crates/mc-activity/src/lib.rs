//! Early chunk eligibility model, not an object scheduler. The host supplies
//! explicit requests; this model does not register work or infer sleep/wake times.

pub use mc_grid::coords::ChunkPos;
use std::collections::HashSet;

pub const PLAYER_RADIUS: u16 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub center: ChunkPos,
    pub radius: u16,
}

impl Area {
    pub fn contains(self, pos: ChunkPos) -> bool {
        let x = u64::from(pos.x.abs_diff(self.center.x));
        let z = u64::from(pos.z.abs_diff(self.center.z));
        let r = u64::from(self.radius);
        x <= r && z <= r && x * x + z * z <= r * r
    }

    /// `full` includes system requests. Eligibility does not mean the page
    /// has arrived: the host may only advance roots from published pages.
    pub fn select_updates(
        self,
        full: &HashSet<ChunkPos>,
        pinned: &HashSet<ChunkPos>,
        updates: &mut HashSet<ChunkPos>,
    ) {
        updates.clear();
        updates.extend(
            full.iter()
                .copied()
                .filter(|&pos| self.contains(pos) || pinned.contains(&pos)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_requests_in_the_disk_or_pinned_are_selected() {
        let center = ChunkPos::new(-4, -1);
        let edge = ChunkPos::new(0, -1);
        let corner = ChunkPos::new(0, 0);
        let far = ChunkPos::new(70, 50);
        let absent = ChunkPos::new(-3, -1);
        let full = HashSet::from([center, edge, corner, far]);
        let area = Area {
            center,
            radius: PLAYER_RADIUS,
        };
        let mut updates = HashSet::new();
        area.select_updates(&full, &HashSet::from([center, far, absent]), &mut updates);
        assert_eq!(updates, HashSet::from([center, edge, far]));

        area.select_updates(&full, &HashSet::new(), &mut updates);
        assert_eq!(updates, HashSet::from([center, edge]));
        Area { radius: 0, ..area }.select_updates(&full, &HashSet::new(), &mut updates);
        assert_eq!(updates, HashSet::from([center]));
    }

    #[test]
    fn opposite_coordinate_limits_do_not_wrap_into_the_disk() {
        let area = Area {
            center: ChunkPos::new(i32::MIN, i32::MIN),
            radius: u16::MAX,
        };
        assert!(!area.contains(ChunkPos::new(i32::MAX, i32::MAX)));
    }
}
