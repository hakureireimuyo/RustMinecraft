struct TerrainUniform {
    view_projection: mat4x4<f32>,
    sun_direction: vec4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    // fog_start, fog_end, exposure, unused
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> terrain: TerrainUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
}

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = terrain.view_projection * vec4<f32>(in.position, 1.0);
    out.world_position = in.position;
    out.normal = in.normal;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let sun = normalize(terrain.sun_direction.xyz);
    let direct = max(dot(normal, sun), 0.0);
    let hemisphere = mix(vec3<f32>(0.24, 0.30, 0.40), vec3<f32>(0.62, 0.72, 0.88), normal.y * 0.5 + 0.5);
    let sun_color = vec3<f32>(1.0, 0.88, 0.72);
    var color = in.color * (hemisphere * 0.84 + sun_color * direct * 1.12);

    let distance = length(in.world_position - terrain.camera_position.xyz);
    let fog = smoothstep(terrain.params.x, terrain.params.y, distance) * 0.58;
    color = mix(color, terrain.fog_color.rgb, fog);
    color = vec3<f32>(1.0) - exp(-color * terrain.params.z);
    return vec4<f32>(color, 1.0);
}
