//! A renderer keeps its last successful selection grouped by quadtree root.
//! Revisions are read-only cursors: a failed upload never consumes changes.
use super::*;

fn root(mut key: TileKey, level: u8) -> TileKey {
    while key.level < level {
        key = key.parent().unwrap();
    }
    key
}

#[derive(Default)]
pub(super) struct Changes {
    reset: u64,
    roots: HashMap<TileKey, u64>,
}

impl TileScheduler {
    pub(super) fn reset_changes(&mut self) {
        self.changes.roots.clear();
        self.changes.reset = self.selection_revision;
    }

    pub(super) fn mark_root(&mut self, key: TileKey) {
        let level = tile_level_for_distance(self.config.as_ref().unwrap().view_radius_blocks);
        self.changes
            .roots
            .insert(root(key, level), self.selection_revision);
    }
}

#[derive(Default)]
pub(crate) struct SelectionCache {
    roots: HashMap<TileKey, Vec<TileKey>>,
    count: usize,
    incremental: bool,
}

pub(crate) struct SelectionPatch {
    roots: HashMap<TileKey, Vec<TileKey>>,
    pub added: Vec<TileKey>,
    pub removed: Vec<TileKey>,
    pub refreshed: Vec<TileKey>,
}

impl SelectionCache {
    pub fn snapshot(
        scheduler: &TileScheduler,
        selection: TileSelection,
        balanced_count: usize,
    ) -> Self {
        let level = tile_level_for_distance(scheduler.config.as_ref().unwrap().view_radius_blocks);
        let count = selection.leaves.len();
        let mut roots = HashMap::<_, Vec<_>>::new();
        for key in selection.leaves {
            roots.entry(root(key, level)).or_default().push(key);
        }
        Self {
            roots,
            count,
            incremental: selection.rejected_budget == 0 && count == balanced_count,
        }
    }

    pub fn patch(
        &self,
        scheduler: &TileScheduler,
        selection_revision: u64,
        revision: u64,
    ) -> Option<SelectionPatch> {
        let config = scheduler.config.as_ref()?;
        if !self.incremental
            || selection_revision < scheduler.changes.reset
            || selection_revision > scheduler.selection_revision
            || config.max_tiles == 0
        {
            return None;
        }
        let focal = focal_px(config.viewport_height_px, config.vertical_fov_rad);
        let mut patch = SelectionPatch {
            roots: HashMap::new(),
            added: Vec::new(),
            removed: Vec::new(),
            refreshed: Vec::new(),
        };
        for (&root, &changed) in &scheduler.changes.roots {
            if changed <= selection_revision {
                continue;
            }
            let mut selection = TileSelection::default();
            let mut budget = config.max_tiles;
            super::super::visit_tile::<false>(
                root,
                config,
                focal,
                &scheduler.published,
                &mut selection,
                &mut budget,
                0,
            );
            if selection.rejected_budget != 0 {
                return None;
            }
            let mut old: HashSet<_> = self
                .roots
                .get(&root)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            for &key in &selection.leaves {
                if !old.remove(&key) {
                    patch.added.push(key);
                } else if scheduler.refreshed_since(key, revision) {
                    patch.refreshed.push(key);
                }
            }
            patch.removed.extend(old);
            patch.roots.insert(root, selection.leaves);
        }
        // A global budget may change the winning roots, so never commit a
        // distance-independent patch when priority ordering matters.
        if self.count - patch.removed.len() + patch.added.len() > config.max_tiles {
            return None;
        }
        Some(patch)
    }

    pub fn commit(&mut self, patch: SelectionPatch) {
        self.count = self.count - patch.removed.len() + patch.added.len();
        self.roots.extend(patch.roots);
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<TileKey> {
        let mut keys: Vec<_> = self.roots.values().flatten().copied().collect();
        keys.sort_unstable();
        keys
    }
}
