//! Incremental movement of a settled horizontal quadtree.
use super::*;
use crate::lod::{TILE_REFINE_ERROR_PX, tile_level_band};
use crate::world::terrain::tile::{refinement_error, root_bounds, tile_aabb_distance};
use glam::Vec3;

#[derive(Clone, Copy)]
pub(super) struct Guard {
    pub(super) eye: Vec3,
    radius: f32,
    leaves: usize,
}

impl TileScheduler {
    pub(super) fn invalidate_guards(&mut self, mut key: TileKey) {
        loop {
            self.guards.remove(&key);
            let Some(parent) = key.parent() else { break };
            key = parent;
        }
    }

    pub(super) fn move_view(&mut self, next: &TileSelectionConfig) -> Option<bool> {
        let old = self.config.as_ref()?;
        if self.needs_reconcile
            || self.pending_count() != 0
            || root_bounds(old) != root_bounds(next)
            || &(TileSelectionConfig {
                camera: next.camera,
                ..old.clone()
            }) != next
        {
            return None;
        }
        let focal = focal_px(next.viewport_height_px, next.vertical_fov_rad);
        let mut changes = Vec::new();
        let mut leaves = 0;
        for root in root_tile_keys(next) {
            leaves += self.check_branch(root, next, focal, &mut changes).1;
        }
        self.config = Some(next.clone());
        // When priorities can affect which nodes fit, rerun the budgeted selection.
        let changed = !changes.is_empty() || leaves > next.max_tiles;
        if changed {
            self.selection_revision = self.selection_revision.wrapping_add(1);
        }
        if leaves > next.max_tiles {
            self.reset_changes();
        }
        for (key, split) in changes {
            self.mark_root(key);
            self.invalidate_guards(key);
            if split {
                self.expand_published(key);
            } else if let Some(children) = key.children() {
                for child in children {
                    self.remove_branch(child);
                }
            }
        }
        Some(changed)
    }

    // Distance to an AABB changes by at most the displacement of the eye. A
    // parent's safe radius is the minimum remaining margin of all descendants.
    fn check_branch(
        &mut self,
        key: TileKey,
        next: &TileSelectionConfig,
        focal: f32,
        changes: &mut Vec<(TileKey, bool)>,
    ) -> (f32, usize) {
        let eye = Vec3::from_array(next.camera);
        if let Some(guard) = self.guards.get(&key) {
            let remaining = guard.radius - guard.eye.distance(eye);
            if remaining > 0. {
                return (remaining, guard.leaves);
            }
        }
        if !self.published.contains_key(&key) || covered_by_near(next, key) {
            return (f32::INFINITY, 0);
        }
        let Some(children) = key.children() else {
            return (f32::INFINITY, 1);
        };
        let summary = &self.published[&key];
        let split = tile_needs_refine(next, focal, key, summary);
        if split != tile_needs_refine(self.config.as_ref().unwrap(), focal, key, summary) {
            changes.push((key, split));
            return (0., 0);
        }
        let distance = tile_aabb_distance(next.camera, key, summary);
        let error_limit =
            refinement_error(key, summary) * focal.abs().max(1.) / TILE_REFINE_ERROR_PX;
        let mut boundary = tile_level_band(key.level).0;
        if error_limit > next.near_plane_blocks.abs().max(f32::EPSILON) {
            boundary = boundary.max(error_limit);
        }
        // Round inward by one block to keep floating-point ties on the exact path.
        let mut radius = (distance - boundary).abs() - 1.;
        let mut leaves = usize::from(!split);
        if split {
            for child in children {
                let (margin, count) = self.check_branch(child, next, focal, changes);
                radius = radius.min(margin);
                leaves += count;
            }
        }
        self.guards.insert(
            key,
            Guard {
                eye,
                radius,
                leaves,
            },
        );
        (radius, leaves)
    }

    // Movement is incremental only when all requested jobs have finished.
    fn remove_branch(&mut self, key: TileKey) {
        if !self.requested.remove(&key) {
            return;
        }
        self.published.remove(&key);
        self.refreshed.remove(&key);
        self.guards.remove(&key);
        if let Some(children) = key.children() {
            for child in children {
                self.remove_branch(child);
            }
        }
    }
}
