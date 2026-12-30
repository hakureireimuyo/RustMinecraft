//! Preserve the game's packed word sizes and the independently replaceable XZ pages.

use mc_content::block::GlassTint;

use super::scene::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Local,
    Sun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Linear,
    Brick,
    Morton,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Brick, Self::Morton];
}

fn interleave(x: usize, z: usize, y: usize, axes: usize) -> usize {
    let mut code = 0;
    for bit in 0..4 {
        let bits = ((x >> bit) & 1) | (((z >> bit) & 1) << 1) | (((y >> bit) & 1) << 2);
        code |= bits << (bit * axes);
    }
    code
}

impl Field {
    // Offsets in u32, including the original WGSL header and absorption table.
    pub fn data_start(self) -> usize {
        match self {
            Self::Local => 4 + 343 * 2 + 2 + 5 * 4,
            Self::Sun => 3 * 4 + 5 * 4,
        }
    }

    pub fn words(self) -> usize {
        match self {
            Self::Local => 112usize.pow(3) / 8,
            Self::Sun => 80usize.pow(3) / 10,
        }
    }

    /// Word relative to masks/cells and bit position within that word.
    pub fn address(self, layout: Layout, [x, y, z]: [usize; 3]) -> (usize, u32) {
        match self {
            Self::Local => {
                let page = (z / 16 * 7 + x / 16) * 256 * 14;
                let (x, z, layer) = (x % 16, z % 16, y / 8);
                let word = match layout {
                    Layout::Linear => (z * 16 + x) * 14 + layer,
                    Layout::Brick => layer * 256 + (z / 4 * 4 + x / 4) * 16 + z % 4 * 4 + x % 4,
                    Layout::Morton => {
                        // Each 16^3 section has only two word layers: insert just one Y bit.
                        let xz = interleave(x, z, 0, 2);
                        y / 16 * 512 + (xz / 4 * 8) + (layer % 2 * 4) + xz % 4
                    }
                };
                (page + word, (y % 8 * 4) as u32)
            }
            Self::Sun => {
                let index = match layout {
                    Layout::Linear => (y * 80 + z) * 80 + x,
                    Layout::Brick => {
                        let brick = (y / 4 * 20 + z / 4) * 20 + x / 4;
                        brick * 64 + (y % 4 * 4 + z % 4) * 4 + x % 4
                    }
                    Layout::Morton => {
                        let section = (y / 16 * 5 + z / 16) * 5 + x / 16;
                        section * 4096 + interleave(x, z, y, 3)
                    }
                };
                // Pack across brick boundaries: no extra padding per brick.
                (index / 10, (index % 10 * 3) as u32)
            }
        }
    }
}

impl Scene {
    pub fn pack(&self, layout: Layout) -> Vec<u32> {
        let start = self.field.data_start();
        // LocalGrid also declares occupied[] and a runtime array (at least one Light).
        let tail = if self.field == Field::Local {
            5488 * 2 + 8
        } else {
            0
        };
        let mut data = vec![0; start + self.field.words() + tail];
        match self.field {
            Field::Local => data[3] = 7,
            Field::Sun => {
                data[3] = 80;
                data[4..7].fill(80);
                for &(cell, _) in &self.cells {
                    for (i, v) in cell.into_iter().enumerate() {
                        data[4 + i] = data[4 + i].min(v as u32);
                        data[8 + i] = data[8 + i].max(v as u32 + 1);
                    }
                }
            }
        }
        for tint in GlassTint::ALL {
            let i = start - 5 * 4 + tint as usize * 4;
            data[i..i + 3].copy_from_slice(&tint.absorption().map(f32::to_bits));
        }
        for &(cell, code) in &self.cells {
            let (word, shift) = self.field.address(layout, cell);
            data[start + word] |= code << shift;
        }
        data
    }
}
