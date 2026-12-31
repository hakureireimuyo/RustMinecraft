//! Fixed-scene reference from TheCMK's Mellow 3.5.1, default Overworld path.
//! The host supplies vertex light levels, AO, sky direction and HDR render targets.

pub const SURFACE: &str = include_str!("reference/surface.wgsl");
pub const DISPLAY: &str = include_str!("reference/display.wgsl");

/// The source uses a 128-pixel high base tile, capped at half resolution,
/// followed by two halvings. Separate textures avoid bleeding across tiles.
pub fn bloom_sizes([w, h]: [u32; 2]) -> [[u32; 2]; 3] {
    let scale = 0.5_f32.min(128. / h as f32);
    [1., 0.5, 0.25]
        .map(|factor| [w, h].map(|side| ((side as f32 * scale * factor).round() as u32).max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_bloom_levels_follow_tile_height_and_half_resolution_cap() {
        assert_eq!(bloom_sizes([960, 540]), [[228, 128], [114, 64], [57, 32]]);
        assert_eq!(bloom_sizes([540, 960]), [[72, 128], [36, 64], [18, 32]]);
        assert_eq!(bloom_sizes([16, 4096]), [[1, 128], [1, 64], [1, 32]]);
        assert_eq!(bloom_sizes([96, 64]), [[48, 32], [24, 16], [12, 8]]);
        assert_eq!(bloom_sizes([16, 16]), [[8, 8], [4, 4], [2, 2]]);
    }
}
