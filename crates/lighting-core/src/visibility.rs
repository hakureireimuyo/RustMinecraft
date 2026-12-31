//! View-independent shadow certificates for a lamp cell and a receiver cell.
use super::bins::{BINS, GRID, LIMIT, Light, SIDE};
use glam::{IVec3, Vec3};
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

pub const WGSL: &str = include_str!("visibility.wgsl");
const EXTENT: usize = (GRID * SIDE) as usize;
const RADIUS: usize = 15;
const STRIDE: usize = 32;
const ROWS: usize = STRIDE * STRIDE;
const CENTER: u32 = 1 << RADIUS;
pub const CAPACITY: usize = u128::BITS as usize;
const REFERENCES: usize = BINS * LIMIT;
pub const BYTES: usize = REFERENCES * 4 + CAPACITY * ROWS * 8;
const _: () = assert!(EXTENT <= 128 && SIDE == 16 && REFERENCES == 21952);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Column {
    occupied: u128,
    solid: u128,
}

impl Column {
    pub fn include(&mut self, from: usize, to: usize, mask: u32) {
        if mask == 0 || from >= to {
            return;
        }
        let bits = (u128::MAX << from) & (u128::MAX >> (128 - to));
        self.occupied |= bits;
        if mask == 3 {
            self.solid |= bits;
        }
    }
}

/// All Y endpoints for which the inclusive interval to the lamp contains no set bit.
fn clear_intervals(bits: u32) -> u32 {
    let lower = bits & (2 * CENTER - 1);
    let upper = bits & !(CENTER - 1);
    let below = u32::MAX << (32 - lower.leading_zeros());
    let above = (upper & upper.wrapping_neg()).wrapping_sub(1);
    below & above
}

#[derive(Clone, Copy)]
struct Prefix {
    occupied: u32,
    solid: u32,
    slice: u32,
    blocked: u32,
}

impl Prefix {
    const EMPTY: Self = Self {
        occupied: 0,
        solid: u32::MAX,
        slice: u32::MAX,
        blocked: 0,
    };
}

/// Sweep each XZ quadrant outwards. A column handles all receiver heights in parallel.
/// A solid slice must be strictly between the endpoints, never the starting surface.
fn bake(columns: &[Column], lamp: IVec3) -> Vec<[u32; 2]> {
    let mut rows = vec![[0; 2]; ROWS];
    let [x, y, z] = lamp.as_uvec3().to_array().map(|v| v as usize - RADIUS);
    for dz in [1, -1] {
        for dx in [1, -1] {
            let mut above = [Prefix::EMPTY; RADIUS + 1];
            for j in 0..=RADIUS {
                let rz = (RADIUS as isize + dz * j as isize) as usize;
                let mut left = Prefix::EMPTY;
                for (i, up) in above.iter_mut().enumerate() {
                    let rx = (RADIUS as isize + dx * i as isize) as usize;
                    let column = columns[(z + rz) * EXTENT + x + rx];
                    // DDA stops on entering the lamp voxel, even for a solid emitter.
                    let keep = if i == 0 && j == 0 { !CENTER } else { u32::MAX };
                    let occupied =
                        ((column.occupied >> y) as u32 & keep) | left.occupied | up.occupied;
                    let full = (column.solid >> y) as u32 & keep;
                    let solid = full & left.solid & up.solid;
                    let slice_x = full & up.slice;
                    let slice_z = full & left.slice;
                    // Move an interior Y plane one step away from the lamp to exclude both ends.
                    let walls = ((solid & (CENTER - 1)) >> 1) | ((solid & !(2 * CENTER - 1)) << 1);
                    rows[rz * STRIDE + rx] = [
                        clear_intervals(occupied),
                        left.blocked | up.blocked | !clear_intervals(walls),
                    ];
                    // A complete YZ (XZ) slice blocks receivers farther along X (Z).
                    left = Prefix {
                        occupied,
                        solid,
                        slice: slice_z,
                        blocked: left.blocked | if i > 0 { clear_intervals(!slice_x) } else { 0 },
                    };
                    *up = Prefix {
                        occupied,
                        solid,
                        slice: slice_x,
                        blocked: up.blocked | if j > 0 { clear_intervals(!slice_z) } else { 0 },
                    };
                }
            }
        }
    }
    rows
}

/// A slot belongs to a source cell, not to a bin reference or a particular light pose.
/// Slot zero means "use DDA"; stale rows are never published while a rebuild is pending.
#[derive(Default)]
pub struct Cache {
    columns: Vec<Column>,
    slots: HashMap<IVec3, u32>,
    references: Vec<u32>,
    dirty: u128,
    reindexed: bool,
}

impl Cache {
    pub fn replace_page(&mut self, px: usize, pz: usize, page: &[Column; 256]) {
        if self.columns.is_empty() {
            self.columns.resize(EXTENT * EXTENT, Column::default());
        }
        let mut changed = false;
        for (z, row) in page.chunks_exact(16).enumerate() {
            let start = (pz * 16 + z) * EXTENT + px * 16;
            let old = &mut self.columns[start..start + 16];
            changed |= old != row;
            old.copy_from_slice(row);
        }
        if changed {
            for (lamp, &slot) in &self.slots {
                if (lamp.x / SIDE).abs_diff(px as i32) <= 1
                    && (lamp.z / SIDE).abs_diff(pz as i32) <= 1
                {
                    self.dirty |= 1 << (slot - 1);
                }
            }
        }
    }

    pub fn reindex(&mut self, lights: &[Light]) {
        let source = |light: &Light| {
            let p = Vec3::from_slice(&light.position_range).floor().as_ivec3();
            (light.position_range[3] > 0.
                && p.min_element() >= RADIUS as i32
                && p.max_element() < (EXTENT - RADIUS) as i32)
                .then_some(p)
        };
        let wanted: HashSet<_> = lights.iter().filter_map(source).collect();
        self.slots.retain(|p, _| wanted.contains(p));
        let mut free = u128::MAX;
        for slot in self.slots.values() {
            free &= !(1 << (slot - 1));
        }
        self.dirty &= !free;
        self.references.clear();
        for light in lights {
            let slot = source(light).map_or(0, |p| {
                if let Some(&slot) = self.slots.get(&p) {
                    return slot;
                }
                if free == 0 {
                    return 0;
                }
                let slot = free.trailing_zeros() + 1;
                self.dirty |= 1 << (slot - 1);
                free &= free - 1;
                self.slots.insert(p, slot);
                slot
            });
            self.references.push(slot);
        }
        self.reindexed = true;
    }

    /// Offsets and payloads are in u32 words, for either a snapshot or incremental upload.
    pub fn flush(&mut self, mut budget: usize, mut write: impl FnMut(usize, &[u32])) {
        if !self.reindexed && self.dirty == 0 {
            return;
        }
        for (&lamp, &slot) in &self.slots {
            let bit = 1 << (slot - 1);
            if self.dirty & bit == 0 {
                continue;
            }
            if budget == 0 {
                break;
            }
            if self.columns.is_empty() {
                self.columns.resize(EXTENT * EXTENT, Column::default());
            }
            let rows = bake(&self.columns, lamp);
            let offset = REFERENCES + (slot as usize - 1) * ROWS * 2;
            write(offset, bytemuck::cast_slice(&rows));
            self.dirty &= !bit;
            budget -= 1;
        }
        if self.dirty == 0 {
            write(0, &self.references);
        } else {
            let mut ready = self.references.clone();
            for slot in &mut ready {
                if *slot != 0 && self.dirty & (1 << (*slot - 1)) != 0 {
                    *slot = 0;
                }
            }
            write(0, &ready);
        }
        self.reindexed = false;
    }
}
