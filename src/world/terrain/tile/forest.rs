use super::super::{TREE_GRID, TREE_MARGIN};
use super::{GRID, Terrain, TileSummary, block};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Forest {
    pub trees: Vec<Canopy>,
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
        self.trees.capacity() * size_of::<Canopy>()
    }
}

impl TileSummary {
    pub(super) fn sample_forest(&mut self, terrain: &Terrain) {
        let step = self.key.sample_step();
        if step > 8 {
            return;
        }
        let [ox, oz] = self.key.origin();
        let width = self.key.width_blocks();
        let cells = |origin: i32| {
            (origin - TREE_MARGIN).div_euclid(TREE_GRID)
                ..=(origin + width - 1 + TREE_MARGIN).div_euclid(TREE_GRID)
        };
        for gz in cells(oz) {
            for gx in cells(ox) {
                let Some(tree) = terrain.tree_site(gx, gz) else {
                    continue;
                };
                // The tile containing the trunk owns the proxy, even at negative coordinates.
                let (x, z) = (tree.x - ox, tree.z - oz);
                if !(0..width).contains(&x) || !(0..width).contains(&z) {
                    continue;
                }
                let index = (z / step) as usize * GRID + (x / step) as usize;
                let Some(base) = self.layers.iter().find_map(|layer| {
                    let top = layer.top[index];
                    (top > 0
                        && layer.material(index) == block::GRASS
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
    }
}
