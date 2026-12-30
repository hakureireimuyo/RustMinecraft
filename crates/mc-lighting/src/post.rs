//! HDR grading and bloom inputs. Hosts own the render targets and pass scheduling.

pub const WGSL: &str = include_str!("post.wgsl");
pub const BLUR: &str = include_str!("blur.wgsl");

/// Round up so each bloom pixel covers at most 4x4 source pixels.
pub fn bloom_size(size: [u32; 2]) -> [u32; 2] {
    size.map(|v| v.div_ceil(4))
}

/// Horizontal and vertical UV steps for a nonempty bloom target.
pub fn blur_steps([w, h]: [u32; 2]) -> [[f32; 4]; 2] {
    [[1. / w as f32, 0., 0., 0.], [0., 1. / h as f32, 0., 0.]]
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PostParams {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    inv_view_proj: [[f32; 4]; 4],
}

impl PostParams {
    pub fn new(size: [u32; 2], daylight: f32, direct: bool, inv_view_proj: [[f32; 4]; 4]) -> Self {
        let [w, h] = bloom_size(size);
        // Drive exposure from daylight, not the brightness of objects passing the camera.
        let exposure = 1.08 + 0.54 * (1.0 - daylight);
        Self {
            a: [exposure, 0.14, 1.02, 1.0],
            b: [0.075, 1.1, size[0] as f32, size[1] as f32],
            c: [u32::from(direct) as f32, daylight, w as f32, h as f32],
            d: [if direct { 0.0 } else { 2.8 }, 2.5, 0.0, 0.0],
            inv_view_proj,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_targets_and_direct_output_match_the_shader_contract() {
        let size = [641, 1];
        let bloom = bloom_size(size);
        assert_eq!(bloom, [161, 1]);
        let [x, y] = blur_steps(bloom);
        assert_eq!([x[0], y[1]], [1. / 161., 1.]);
        let params = PostParams::new(size, 0.5, true, [[0.; 4]; 4]);
        assert_eq!(std::mem::size_of::<PostParams>(), 128);
        assert_eq!(params.c, [1., 0.5, 161., 1.]);
        assert_eq!(params.d[0], 0.);
    }
}
