use super::super::{TREE_GRID, TREE_MARGIN, cell_hash};
use super::{GRID, Terrain, TileSummary, block};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Forest {
    pub trees: Vec<Canopy>,
    pub coverage: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Canopy {
    pub x: u16,
    pub z: u16,
    pub base: u16,
    pub top: u16,
}

impl Forest {
    pub(super) fn byte_size(&self) -> usize {
        self.trees.capacity() * size_of::<Canopy>() + self.coverage.capacity()
    }
}

impl TileSummary {
    pub(super) fn sample_forest(&mut self, terrain: &Terrain) {
        self.sample_unknown_forest(terrain, |_, _| true);
    }

    pub(super) fn sample_unknown_forest(
        &mut self,
        terrain: &Terrain,
        unknown: impl Fn(i32, i32) -> bool,
    ) {
        let step = self.key.sample_step();
        let coarse = step > 8;
        if coarse {
            self.forest.coverage.resize(GRID * GRID, 0);
        }
        // 全球对齐的候选组。步长 64/128 时每组抽一棵，按组面积加权。
        let stride = (step / 32).max(1);
        let [ox, oz] = self.key.origin();
        let width = self.key.width_blocks();
        let cells = |origin: i32| {
            (origin - TREE_MARGIN).div_euclid(TREE_GRID * stride)
                ..=(origin + width - 1 + TREE_MARGIN).div_euclid(TREE_GRID * stride)
        };
        for gz in cells(oz) {
            for gx in cells(ox) {
                let hash = cell_hash(terrain.config.seed ^ 0x73b1_ef92, gx, gz);
                let site_x = gx * stride + (hash % stride as u32) as i32;
                let site_z = gz * stride + ((hash >> 16) % stride as u32) as i32;
                let Some(tree) = terrain.tree_site(site_x, site_z) else {
                    continue;
                };
                // The tile containing the trunk owns the proxy, even at negative coordinates.
                let (x, z) = (tree.x - ox, tree.z - oz);
                if !(0..width).contains(&x) || !(0..width).contains(&z) {
                    continue;
                }
                if !unknown(tree.x, tree.z) {
                    continue;
                }
                let index = (z / step) as usize * GRID + (x / step) as usize;
                if coarse {
                    self.forest.coverage[index] += 1;
                    continue;
                }
                let Some(base) = self.layers.iter().find_map(|layer| {
                    let top = layer.top[index];
                    (top > 0
                        && block::is_grass(layer.material(index))
                        && tree.base_y.abs_diff(top as usize) <= 6)
                        .then_some(top)
                }) else {
                    continue;
                };
                let top = base + tree.trunk_height as u16;
                if top as usize > terrain.height() {
                    continue;
                }
                self.forest.trees.push(Canopy {
                    x: x as u16,
                    z: z as u16,
                    base,
                    top,
                });
                self.max_height = self.max_height.max(top);
                self.max_solid = self.max_solid.max(top);
            }
        }
        // 近景树冠投影为 5×5 去掉四角。仅在采样列的原始地面上保留覆盖率。
        let area = step * step;
        for (index, count) in self.forest.coverage.iter_mut().enumerate() {
            if *count == 0 {
                continue;
            }
            let x = ox + (index % GRID) as i32 * step;
            let z = oz + (index / GRID) as i32 * step;
            let ground = terrain.relief_info(x as f32, z as f32);
            let covered = i32::from(*count) * 21 * stride * stride;
            *count = if ground.habitat.trees > 0.0 && ground.height == self.height_grid[index] as usize {
                ((covered * 255 + area / 2) / area).min(255) as u8
            } else {
                0
            };
        }
    }
}
