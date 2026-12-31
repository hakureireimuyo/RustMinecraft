struct Sky {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) direction: vec3<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> Sky {
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    let clip = vec4<f32>(corner * 2.0 - 1.0, 1.0, 1.0);
    let world = globals.inv_view_proj * clip;
    return Sky(clip, world.xyz / world.w - globals.eye.xyz);
}
