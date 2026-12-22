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
    // [voxel_ao, height_norm, sky_openness, scale_tag]
    @location(2) intrinsic: vec4<f32>,
    // [+X, -X, +Z, -Z] slanted voxel self-occlusion, or ground albedo when scale_tag == 0
    @location(3) occ_cardinal: vec4<f32>,
}

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) intrinsic: vec4<f32>,
    @location(2) occ_cardinal: vec4<f32>,
}

@vertex
fn vs_voxel(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = scene.view_projection * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.intrinsic = in.intrinsic;
    out.occ_cardinal = in.occ_cardinal;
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
        vec3<f32>(0.11, 0.17, 0.28),
        vec3<f32>(0.34, 0.43, 0.56),
        smoothstep(0.06, 0.42, light),
    );
    color = mix(
        color,
        vec3<f32>(0.76, 0.80, 0.86),
        smoothstep(0.36, 0.72, light),
    );
    let warm_weight = clamp(smoothstep(0.72, 0.98, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.96, 0.88, 0.74), warm_weight);
}

@fragment
fn fs_near(in: VertexOut) -> @location(0) vec4<f32> {
    if (in.intrinsic.w < 0.5) {
        let ground = clamp(in.occ_cardinal.rgb * scene.controls.y, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(ground, 1.0);
    }

    let n = normalize(in.normal);
    let sun = normalize(scene.sun_and_warmth.xyz);
    let ao = clamp(in.intrinsic.x * mix(0.64, 1.0, in.intrinsic.z), 0.0, 1.0);
    let height_norm = clamp(in.intrinsic.y, 0.0, 1.0);

    let raw_shadow = sample_cardinal_occ(in.occ_cardinal, sun.xz);
    let self_shadow = raw_shadow * mix(1.0, 0.35, smoothstep(0.65, 0.96, sun.y));

    let ndotl = dot(n, sun);
    let smooth_dir = clamp((ndotl + 0.16) / 1.16, 0.0, 1.0);
    let stepped_dir = floor(smooth_dir * 4.0 + 0.35) / 4.0;
    let face_dir = clamp(mix(smooth_dir, stepped_dir, 0.45), 0.0, 1.0);

    let sky_hemi = (0.16 + 0.15 * clamp(n.y * 0.5 + 0.5, 0.0, 1.0) + 0.10 * height_norm)
        * mix(0.45, 1.0, ao);
    let visibility = (1.0 - 0.64 * self_shadow) * mix(0.54, 1.0, ao);
    let light = clamp(sky_hemi + 0.84 * face_dir * visibility, 0.0, 1.0);

    var color = near_cloud_palette(light, scene.sun_and_warmth.w);
    color = clamp(color * scene.controls.y, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, 1.0);
}

struct AtlasBakeOut {
    // Premultiplied [n_right * 0.5 + 0.5, n_up * 0.5 + 0.5, combined_ao, 1.0]
    @location(0) geo: vec4<f32>,
    // Premultiplied [occ_right, occ_left, occ_away, height_norm]
    @location(1) occ: vec4<f32>,
}

@fragment
fn fs_atlas_bake(in: VertexOut) -> AtlasBakeOut {
    let n = normalize(in.normal);
    let n_right = clamp(dot(n, scene.cam_right.xyz), -1.0, 1.0);
    let n_up = clamp(dot(n, scene.cam_up.xyz), -1.0, 1.0);
    let ao_combined = clamp(in.intrinsic.x * mix(0.62, 1.0, in.intrinsic.z), 0.0, 1.0);

    let right_xz = scene.cam_right.xz;
    let away_xz = -scene.cam_to_eye.xz;
    let occ_right = sample_cardinal_occ(in.occ_cardinal, right_xz);
    let occ_left = sample_cardinal_occ(in.occ_cardinal, -right_xz);
    let occ_away = sample_cardinal_occ(in.occ_cardinal, away_xz);

    var out: AtlasBakeOut;
    out.geo = vec4<f32>(n_right * 0.5 + 0.5, n_up * 0.5 + 0.5, ao_combined, 1.0);
    out.occ = vec4<f32>(occ_right, occ_left, occ_away, clamp(in.intrinsic.y, 0.0, 1.0));
    return out;
}
