//! Local edge checks on the committed quadtree. Only an edge with a changed
//! endpoint can acquire a new level gap. Missing child summaries can also arrive
//! without changing the selected keys, so keep those edges in the work set.
use super::*;
use crate::lod::TILE_MAX_LEVEL;

#[derive(Default)]
pub(crate) struct Topology {
    pub leaves: HashSet<TileKey>,
    waiting: HashSet<TileKey>,
}

pub(crate) fn adjacent(key: TileKey, leaves: &HashSet<TileKey>, out: &mut HashSet<TileKey>) {
    let [x, z] = key.origin();
    let w = key.width_blocks();
    for (a, b, dx, dz) in [
        (x - 1, z, 0, 1),
        (x + w, z, 0, 1),
        (x, z - 1, 1, 0),
        (x, z + w, 1, 0),
    ] {
        let mut offset = 0;
        while offset < w {
            if let Some(other) = find_leaf(leaves, a + dx * offset, b + dz * offset, TILE_MAX_LEVEL)
            {
                out.insert(other);
                offset += other.width_blocks();
            } else {
                offset += TILE_BASE_BLOCKS;
            }
        }
    }
}

fn frontier(old: &HashSet<TileKey>, new: &HashSet<TileKey>) -> HashSet<TileKey> {
    if old.is_empty() || new.is_empty() {
        return new.clone();
    }
    let changes: Vec<_> = old.symmetric_difference(new).copied().collect();
    if changes.len() >= new.len().div_ceil(2) {
        return new.clone();
    }
    let mut touched = HashSet::new();
    for key in changes {
        if new.contains(&key) {
            touched.insert(key);
        }
        // On a jump or first load the entire new set is cheaper than tracing
        // thousands of edges. Never enumerate the interior of a coarse tile.
        if touched.len() >= new.len().div_ceil(2) {
            return new.clone();
        }
        adjacent(key, new, &mut touched);
    }
    touched
}

impl Topology {
    pub fn update(
        &self,
        selected: &[TileKey],
        summaries: &HashMap<TileKey, TileSummary>,
    ) -> (Self, HashSet<TileKey>) {
        let mut leaves: HashSet<_> = selected.iter().copied().collect();
        let mut touched = frontier(&self.leaves, &leaves);
        let mut queue: Vec<_> = touched.iter().copied().collect();
        queue.extend(
            self.waiting
                .intersection(&leaves)
                .filter(|key| !touched.contains(key))
                .copied(),
        );
        let mut checks = HashSet::new();
        let mut waiting = HashSet::new();
        let mut forced = false;
        // Undo any previous balance-only splits by starting from the raw selection.
        // Each forced split can propagate to a coarser neighbor along its perimeter.
        while let Some(key) = queue.pop() {
            waiting.remove(&key);
            if !leaves.contains(&key) {
                continue;
            }
            let Some(coarse) = edge_neighbor(key, &leaves, TILE_MAX_LEVEL) else {
                continue;
            };
            if coarse.level <= key.level + 1 {
                continue;
            }
            let children = coarse.children().unwrap();
            if !children.iter().all(|c| summaries.contains_key(c)) {
                waiting.insert(key);
                continue;
            }
            forced = true;
            leaves.remove(&coarse);
            waiting.remove(&coarse);
            leaves.extend(children);
            queue.extend(children);
            adjacent(coarse, &leaves, &mut checks);
            queue.extend(checks.drain());
        }
        if forced {
            touched = frontier(&self.leaves, &leaves);
        }
        (Self { leaves, waiting }, touched)
    }
}

impl Topology {
    // Temporarily expose the proposed leaves to the mesh builder. Keep waiting
    // edges separate until upload succeeds, and fall back if balancing cascades.
    pub fn stage_edges(
        &mut self,
        added: &[TileKey],
        removed: &[TileKey],
        summaries: &HashMap<TileKey, TileSummary>,
    ) -> Option<(HashSet<TileKey>, HashSet<TileKey>)> {
        self.replace(added, removed);
        let mut touched: HashSet<_> = added.iter().copied().collect();
        for &key in added.iter().chain(removed) {
            adjacent(key, &self.leaves, &mut touched);
        }
        let mut waiting = HashSet::new();
        for &key in touched.union(&self.waiting) {
            if !self.leaves.contains(&key) {
                continue;
            }
            let Some(coarse) = edge_neighbor(key, &self.leaves, TILE_MAX_LEVEL) else {
                continue;
            };
            if coarse.level <= key.level + 1 {
                continue;
            }
            if coarse
                .children()
                .unwrap()
                .iter()
                .all(|c| summaries.contains_key(c))
            {
                self.replace(removed, added);
                return None;
            }
            waiting.insert(key);
        }
        Some((touched, waiting))
    }

    pub fn replace(&mut self, added: &[TileKey], removed: &[TileKey]) {
        for key in removed {
            let existed = self.leaves.remove(key);
            debug_assert!(existed);
        }
        self.leaves.extend(added.iter().copied());
    }

    pub fn commit_edges(&mut self, waiting: HashSet<TileKey>) {
        self.waiting = waiting;
    }
}
