//! TheCMK's Mellow 3.5.1, default Overworld path. Surface lighting needs
//! vertex light levels and AO. The display pass accepts any linear HDR scene.

pub const SURFACE: &str = include_str!("reference/surface.wgsl");
pub const DISPLAY: &str = include_str!("reference/display.wgsl");

pub fn display_shader(srgb_target: bool) -> String {
    let entry_points = include_str!("reference/post.wgsl");
    format!("const SRGB_TARGET: bool = {srgb_target};\n{DISPLAY}\n{entry_points}")
}

/// Each step samples the previous output (initially the scene). Upsampling
/// adds the matching finer level and must write to a separate texture.
pub struct BloomStep {
    pub size: [u32; 2],
    pub detail: Option<usize>,
}

pub fn bloom_steps(size: [u32; 2]) -> [BloomStep; 5] {
    let sizes = bloom_sizes(size);
    [(0, None), (1, None), (2, None), (1, Some(1)), (0, Some(0))].map(|(level, detail)| BloomStep {
        size: sizes[level],
        detail,
    })
}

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
