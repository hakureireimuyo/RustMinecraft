@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

@vertex
fn vs_shadow(@location(0) p: vec3<f32>, @builtin(instance_index) layer: u32)
    -> @builtin(position) vec4<f32> {
    return globals.light_view_proj[layer] * vec4<f32>(p, 1.0);
}

fn shadow_distance(world: vec3<f32>, dist: f32) -> f32 { return dist; }
