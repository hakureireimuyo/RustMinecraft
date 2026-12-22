struct VoxelUniform {
    view_projection: mat4x4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_to_eye: vec4<f32>,
    // xyz = world sun unit vector, w = warmth
    sun_and_warmth: vec4<f32>,
    // x = haze, y = exposure
    controls: vec4<f32>,
}

@group(0) @binding(0) var<uniform> scene: VoxelUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // [local_thickness, height_norm, sky_openness, tier_tag]
    @location(2) intrinsic: vec4<f32>,
    // [+X, -X, +Z, -Z] soft macro optical shadow, or ground albedo when tier_tag == 0
    @location(3) occ_cardinal: vec4<f32>,
}

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) intrinsic: vec4<f32>,
    @location(2) occ_cardinal: vec4<f32>,
    @location(3) ray_depth: f32,
}

@vertex
fn vs_voxel(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = scene.view_projection * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.intrinsic = in.intrinsic;
    out.occ_cardinal = in.occ_cardinal;
    // Signed distance along orthographic sightline `forward = -cam_to_eye`.
    out.ray_depth = -dot(in.position, scene.cam_to_eye.xyz);
    return out;
}

fn sample_cardinal_occ(occ: vec4<f32>, dir_xz: vec2<f32>) -> f32 {
    let len = length(dir_xz);
    if (len < 1e-4) {
        return 0.25 * (occ.x + occ.y + occ.z + occ.w);
    }
    let d = dir_xz / len;
    let wx_pos = max(d.x, 0.0);
    let wx_neg = max(-d.x, 0.0);
    let wz_pos = max(d.y, 0.0);
    let wz_neg = max(-d.y, 0.0);
    return wx_pos * wx_pos * occ.x
         + wx_neg * wx_neg * occ.y
         + wz_pos * wz_pos * occ.z
         + wz_neg * wz_neg * occ.w;
}

fn near_cloud_palette(light: f32, warmth: f32) -> vec3<f32> {
    var color = mix(
        vec3<f32>(0.22, 0.30, 0.44),
        vec3<f32>(0.48, 0.57, 0.70),
        smoothstep(0.05, 0.42, light),
    );
    color = mix(
        color,
        vec3<f32>(0.84, 0.87, 0.92),
        smoothstep(0.36, 0.74, light),
    );
    let warm_weight = clamp(smoothstep(0.70, 0.98, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.99, 0.93, 0.82), warm_weight);
}

@fragment
fn fs_near(in: VertexOut) -> @location(0) vec4<f32> {
    if (in.intrinsic.w < 0.5) {
        let ground = clamp(in.occ_cardinal.rgb * scene.controls.y, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(ground, 1.0);
    }

    let n = normalize(in.normal);
    let sun = normalize(scene.sun_and_warmth.xyz);
    let thickness = clamp(in.intrinsic.x, 0.14, 1.0);
    let height_norm = clamp(in.intrinsic.y, 0.0, 1.0);
    let sky_open = clamp(in.intrinsic.z, 0.20, 1.0);

    let raw_shadow = sample_cardinal_occ(in.occ_cardinal, sun.xz);
    let macro_shadow = raw_shadow * mix(1.0, 0.32, smoothstep(0.65, 0.96, sun.y));

    // Clean orthogonal face shading + soft internal multiple scattering (no dark crevice lines).
    let ndotl = dot(n, sun);
    let face_dir = clamp((ndotl + 0.28) / 1.28, 0.0, 1.0);
    let top_boost = max(n.y, 0.0) * 0.14;
    let bottom_dim = max(-n.y, 0.0) * mix(0.08, 0.24, thickness);

    // Thin outer slabs scatter more ambient/transmitted light; thick undersides stay cool blue-grey.
    let multi_scatter = (0.26 + 0.18 * height_norm + 0.10 * (1.0 - thickness)) * sky_open;
    let direct_vis = 1.0 - 0.52 * macro_shadow;
    let light = clamp(
        multi_scatter + top_boost - bottom_dim + 0.68 * face_dir * direct_vis,
        0.0,
        1.0,
    );

    var color = near_cloud_palette(light, scene.sun_and_warmth.w);
    // Subtle translucent blend toward sky blue on thin peripheral skirt slabs.
    let sky_bg = vec3<f32>(0.20, 0.36, 0.56);
    let thin_trans = (1.0 - smoothstep(0.16, 0.52, thickness)) * 0.26;
    color = mix(color, sky_bg, thin_trans);
    color = clamp(color * scene.controls.y, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, 1.0);
}

struct AtlasBakeOut {
    // Premultiplied [n_right * 0.5 + 0.5, n_up * 0.5 + 0.5, sky_openness, 1.0]
    @location(0) geo: vec4<f32>,
    // Premultiplied [occ_right, occ_left, occ_away, height_norm]
    @location(1) occ: vec4<f32>,
}

@fragment
fn fs_atlas_bake(in: VertexOut) -> AtlasBakeOut {
    let n = normalize(in.normal);
    let n_right = clamp(dot(n, scene.cam_right.xyz), -1.0, 1.0);
    let n_up = clamp(dot(n, scene.cam_up.xyz), -1.0, 1.0);
    let sky_open = clamp(in.intrinsic.z, 0.0, 1.0);

    let right_xz = scene.cam_right.xz;
    let away_xz = -scene.cam_to_eye.xz;
    let occ_right = sample_cardinal_occ(in.occ_cardinal, right_xz);
    let occ_left = sample_cardinal_occ(in.occ_cardinal, -right_xz);
    let occ_away = sample_cardinal_occ(in.occ_cardinal, away_xz);

    var out: AtlasBakeOut;
    out.geo = vec4<f32>(n_right * 0.5 + 0.5, n_up * 0.5 + 0.5, sky_open, 1.0);
    out.occ = vec4<f32>(occ_right, occ_left, occ_away, clamp(in.intrinsic.y, 0.0, 1.0));
    return out;
}

// Exact analytical geometric chord length through the watertight boxy cloud hull:
// sums (+z_exit) on back faces and (-z_enter) on front faces via additive blending.
@fragment
fn fs_chord_bake(in: VertexOut) -> @location(0) vec4<f32> {
    let facing = dot(in.normal, scene.cam_to_eye.xyz);
    if (abs(facing) < 1e-4) {
        return vec4<f32>(0.0);
    }
    let signed_depth = select(in.ray_depth, -in.ray_depth, facing > 0.0);
    return vec4<f32>(signed_depth, 0.0, 0.0, 0.0);
}
