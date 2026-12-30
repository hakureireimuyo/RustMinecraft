struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_view_proj: array<mat4x4<f32>, 4>,
    camera_anchor: vec4<i32>,
    eye: vec4<f32>,
    sun: vec4<f32>,
    sun_light: vec4<f32>,
    sky_light: vec4<f32>,
    sky_phase: vec4<f32>,
    sky_params: vec4<f32>,
    horizon_color: vec4<f32>,
    zenith_color: vec4<f32>,
    shadow_splits: vec4<f32>,
    shadow_depth: vec4<f32>,
    shadow_texel: vec4<f32>,
    material_flags: vec4<u32>,
};
@group(0) @binding(0) var<uniform> globals: Globals;

@group(0) @binding(3) var<storage, read> glass: GlassVolume;
@group(0) @binding(4) var<storage, read> local_grid: LocalGrid;
