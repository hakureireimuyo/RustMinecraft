//! A conservative segment query independent of the packed DDA word layout.
use super::bins::{GRID, SIDE};

pub const WGSL: &str = include_str!("occupancy.wgsl");
pub const EDGE: usize = 4;
pub const TILES: usize = (GRID * SIDE) as usize / EDGE;
pub type Tile = [u32; 4];

const _: () = assert!((GRID * SIDE) as usize % EDGE == 0);

/// Input is the local mask snapshot, with one entry per occupied cell.
/// Each 64-bit plane is split at Y=2. OR means possibly occupied, AND means solid.
pub fn pack(masks: &[([usize; 3], u32)]) -> Vec<Tile> {
    let mut tiles = vec![[0; 4]; TILES.pow(3)];
    for &([x, y, z], mask) in masks {
        let tile = &mut tiles[(y / EDGE * TILES + z / EDGE) * TILES + x / EDGE];
        let slot = (y % EDGE * EDGE + z % EDGE) * EDGE + x % EDGE;
        let word = slot / 32;
        let bit = 1 << (slot % 32);
        if (1..=3).contains(&mask) {
            tile[word] |= bit; // Slabs and full cells.
        }
        if mask >= 3 {
            tile[word + 2] |= bit; // Full cells and glass.
        }
    }
    tiles
}
