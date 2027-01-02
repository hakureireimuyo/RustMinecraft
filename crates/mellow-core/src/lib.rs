//! Standalone Mellow shader package: low-sun mountain silhouette lighting,
//! umbra-aware aerial perspective, screen-space ridge crepuscular rays (Tyndall effect),
//! three-level bloom and Uchimura display tonemapping.

use glam::{Mat4, Vec3, Vec4};

pub const SURFACE: &str = include_str!("surface.wgsl");
pub const DISPLAY: &str = include_str!("display.wgsl");
pub const SKY: &str = include_str!("sky.wgsl");

const COMMON_LIGHT: &str = include_str!("light.wgsl");
const SHAFTS: &str = include_str!("shafts.wgsl");
const POST_ENTRIES: &str = include_str!("post.wgsl");

const SURFACE_AIR_COLOR: &str = r#"
fn air_color(ray: vec3<f32>) -> vec3<f32> {
    let base = base_air_color(ray);
    let twilight = clamp(globals.sky_phase.y, 0.0, 1.0);
    let low_sun = twilight * (1.0 - smoothstep(0.06, 0.32, globals.sun.y));
    if low_sun <= 0.0 {
        return base;
    }
    let solar_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let ray_flat = ray.xz / max(length(ray.xz), 0.0001);
    let toward = max(dot(ray_flat, solar_flat), 0.0);
    let in_umbra = low_sun * smoothstep(0.08, 0.56, toward);
    return mix(base, umbra_air_color(ray), in_umbra);
}
"#;

const SKY_AIR_COLOR: &str = r#"
fn air_color(ray: vec3<f32>) -> vec3<f32> {
    return base_air_color(ray);
}
"#;

/// Surface lighting WGSL with umbra-aware aerial perspective for terrain and vegetation.
/// `observer_expr` reads the camera's anchor-relative eye position in the host's `Globals`.
pub fn surface_light_shader(observer_expr: &str) -> String {
    format!(
        "fn mellow_observer() -> vec3<f32> {{ return {observer_expr}; }}\n{COMMON_LIGHT}\n{SURFACE_AIR_COLOR}"
    )
}

/// Sky lighting WGSL keeping unoccluded horizon scattering for skybox background and far clouds.
pub fn sky_light_shader(observer_expr: &str) -> String {
    format!(
        "fn mellow_observer() -> vec3<f32> {{ return {observer_expr}; }}\n{COMMON_LIGHT}\n{SKY_AIR_COLOR}"
    )
}

/// Full display WGSL including screen-space crepuscular rays, 3-level bloom and Uchimura grading.
pub fn display_shader(srgb_target: bool, depth_samples: u32) -> String {
    let depth = if depth_samples <= 1 {
        "texture_depth_2d"
    } else {
        "texture_depth_multisampled_2d"
    };
    format!(
        "alias SceneDepth = {depth};\nconst SRGB_TARGET: bool = {srgb_target};\n{DISPLAY}\n{SHAFTS}\n{POST_ENTRIES}"
    )
}

/// Half-resolution render target size for screen-space crepuscular rays.
pub fn shaft_size([w, h]: [u32; 2]) -> [u32; 2] {
    [w.div_ceil(2).max(1), h.div_ceil(2).max(1)]
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DisplayParams {
    pub sun_clip: [f32; 4],
    pub sun_dir_strength: [f32; 4],
    pub shaft_color_g: [f32; 4],
    pub viewport: [f32; 4],
    pub dir_view_proj: [[f32; 4]; 4],
    pub dir_inv_view_proj: [[f32; 4]; 4],
}

impl DisplayParams {
    pub const MIE_G: f32 = 0.76;

    pub fn new(
        size: [u32; 2],
        view_proj: Mat4,
        camera_local: Vec3,
        sun_dir: Vec3,
        overcast: f32,
        fog_coverage: f32,
    ) -> Self {
        let [w, h] = [size[0].max(1), size[1].max(1)];
        let [sw, sh] = shaft_size([w, h]);
        let sun = sun_dir.try_normalize().unwrap_or(Vec3::Y);
        let dir_vp = view_proj * Mat4::from_translation(camera_local);
        let dir_inv_vp = dir_vp.inverse();
        let sun_clip = dir_vp * Vec4::new(sun.x, sun.y, sun.z, 0.0);

        let elev_deg = sun.y.clamp(-1.0, 1.0).asin().to_degrees();
        let strength = shaft_elevation_weight(elev_deg)
            * (1.0 - overcast.clamp(0.0, 1.0) * 0.85)
            * (1.0 - fog_coverage.clamp(0.0, 1.0));
        let warm_t = smoothstep(0.0, 14.0, elev_deg);
        let tint = Vec3::new(1.10, 0.58, 0.21).lerp(Vec3::new(1.02, 0.82, 0.54), warm_t);

        Self {
            sun_clip: sun_clip.to_array(),
            sun_dir_strength: [sun.x, sun.y, sun.z, strength],
            shaft_color_g: [tint.x, tint.y, tint.z, Self::MIE_G],
            viewport: [w as f32, h as f32, sw as f32, sh as f32],
            dir_view_proj: dir_vp.to_cols_array_2d(),
            dir_inv_view_proj: dir_inv_vp.to_cols_array_2d(),
        }
    }
}

pub fn shaft_elevation_weight(elevation_deg: f32) -> f32 {
    smoothstep(-2.2, 0.3, elevation_deg) * (1.0 - smoothstep(8.0, 18.0, elevation_deg))
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
    use glam::camera::rh;

    #[test]
    fn three_bloom_levels_follow_tile_height_and_half_resolution_cap() {
        assert_eq!(bloom_sizes([960, 540]), [[228, 128], [114, 64], [57, 32]]);
        assert_eq!(bloom_sizes([540, 960]), [[72, 128], [36, 64], [18, 32]]);
        assert_eq!(bloom_sizes([16, 4096]), [[1, 128], [1, 64], [1, 32]]);
        assert_eq!(bloom_sizes([96, 64]), [[48, 32], [24, 16], [12, 8]]);
        assert_eq!(bloom_sizes([16, 16]), [[8, 8], [4, 4], [2, 2]]);
        assert_eq!(shaft_size([961, 540]), [481, 270]);
    }

    #[test]
    fn shaft_strength_activates_only_at_low_sun_and_clears_under_overcast_or_fog() {
        let vp = Mat4::IDENTITY;
        let low = Vec3::new(-0.998, 2.0_f32.to_radians().sin(), 0.0).normalize();
        let noon = Vec3::new(0.2, 60.0_f32.to_radians().sin(), 0.0).normalize();
        let night = Vec3::new(0.6, (-20.0_f32).to_radians().sin(), 0.0).normalize();

        let clear_low = DisplayParams::new([960, 540], vp, Vec3::ZERO, low, 0.0, 0.0);
        assert!(clear_low.sun_dir_strength[3] > 0.95);
        let foggy_low = DisplayParams::new([960, 540], vp, Vec3::ZERO, low, 0.0, 1.0);
        assert_eq!(foggy_low.sun_dir_strength[3], 0.0);
        let noon_params = DisplayParams::new([960, 540], vp, Vec3::ZERO, noon, 0.0, 0.0);
        assert_eq!(noon_params.sun_dir_strength[3], 0.0);
        let night_params = DisplayParams::new([960, 540], vp, Vec3::ZERO, night, 0.0, 0.0);
        assert_eq!(night_params.sun_dir_strength[3], 0.0);
    }

    #[test]
    fn homogeneous_clip_march_is_translation_invariant_and_safe_across_all_angles() {
        let sun = Vec3::new(-0.998, 0.04, -0.05).normalize();
        let local_eye = Vec3::new(0.73, 0.41, 0.89);
        let proj = rh::proj::directx::perspective(70_f32.to_radians(), 16.0 / 9.0, 0.05, 6144.0);

        for pitch_deg in [-89.0_f32, -45.0, 0.0, 25.0, 85.0] {
            for yaw_deg in (0..360).step_by(15) {
                let yaw = (yaw_deg as f32).to_radians();
                let pitch = pitch_deg.to_radians();
                let dir = Vec3::new(
                    pitch.cos() * yaw.cos(),
                    pitch.sin(),
                    pitch.cos() * yaw.sin(),
                )
                .normalize();
                let view = rh::view::look_to_mat4(local_eye, dir, Vec3::Y);
                let params = DisplayParams::new([960, 540], proj * view, local_eye, sun, 0.0, 0.0);
                let dir_vp = Mat4::from_cols_array_2d(&params.dir_view_proj);
                let dir_inv_vp = Mat4::from_cols_array_2d(&params.dir_inv_view_proj);
                let c_sun = Vec4::from_array(params.sun_clip);

                for ndc in [(-0.8_f32, -0.6_f32), (0.0, 0.0), (0.85, 0.5)] {
                    let unproj = dir_inv_vp * Vec4::new(ndc.0, ndc.1, 0.5, 1.0);
                    let ray = (unproj.truncate() / unproj.w).normalize();
                    let c_pix = dir_vp * Vec4::new(ray.x, ray.y, ray.z, 0.0);
                    assert!(c_pix.w > 0.0);
                    let roundtrip = c_pix.truncate() / c_pix.w;
                    assert!((roundtrip.x - ndc.0).abs() < 1e-4);
                    assert!((roundtrip.y - ndc.1).abs() < 1e-4);

                    if ray.dot(sun) > 0.15 {
                        for step in 0..32 {
                            let alpha = step as f32 / 32.0;
                            let c = c_pix.lerp(c_sun, alpha);
                            if c.w <= 1e-4 {
                                break;
                            }
                            let p = c.truncate() / c.w;
                            assert!(p.is_finite());
                        }
                    }
                }
            }
        }
    }
}
