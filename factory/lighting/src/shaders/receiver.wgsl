// One pixel per block on a fixed horizontal plane, even when the camera turns away.
@group(0) @binding(3) var<uniform> receiver_origin: vec4<f32>;

@vertex
fn vs_receiver(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_receiver(@builtin(position) pixel: vec4<f32>) -> @location(0) f32 {
    let world = receiver_origin.xyz + vec3<f32>(pixel.x, 0.0, pixel.y);
    return sun_visibility(world, vec3<f32>(0.0, 1.0, 0.0), distance(world, globals.eye.xyz));
}
