//! Preserve the game's packed word sizes and the independently replaceable XZ pages.

use mc_content::block::GlassTint;

use super::scene::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Local,
    Sun,
}

pub(super) use super::core::layout::Layout;

impl Layout {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Brick, Self::Morton];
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
                let word = layout.local_word(x, z, layer);
                (page + word, (y % 8 * 4) as u32)
            }
            Self::Sun => {
                let index = layout.sun_cell(x, y, z);
                // Pack across brick boundaries: no extra padding per brick.
                (index / 10, (index % 10 * 3) as u32)
            }
        }
    }
}

impl Scene {
    pub fn pack(&self, layout: Layout) -> Vec<u32> {
        self.field.pack(layout, &self.cells)
    }
}

impl Field {
    pub fn pack(self, layout: Layout, cells: &[([usize; 3], u32)]) -> Vec<u32> {
        let start = self.data_start();
        // LocalGrid also declares occupied[] and a runtime array (at least one Light).
        let tail = if self == Field::Local {
            5488 * 2 + 8
        } else {
            0
        };
        let mut data = vec![0; start + self.words() + tail];
        match self {
            Field::Local => data[3] = 7,
            Field::Sun => {
                data[3] = 80;
                data[4..7].fill(80);
                for &(cell, _) in cells {
                    for (i, v) in cell.into_iter().enumerate() {
                        data[4 + i] = data[4 + i].min(v as u32);
                        data[8 + i] = data[8 + i].max(v as u32 + 1);
                    }
                }
            }
        }
        for tint in GlassTint::ALL {
            let i = start - 5 * 4 + tint as usize * 4;
            data[i..i + 3].copy_from_slice(&tint.transmission().map(|v| (-v.ln()).to_bits()));
        }
        for &(cell, code) in cells {
            let (word, shift) = self.address(layout, cell);
            data[start + word] |= code << shift;
        }
        data
    }
}
