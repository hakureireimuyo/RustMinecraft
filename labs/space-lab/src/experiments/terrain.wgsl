struct TerrainUniform {
    view_projection: mat4x4<f32>,
    light_direction: vec4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    // fog_start, fog_end, exposure, reference_relief
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> terrain: TerrainUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
}

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = terrain.view_projection * vec4<f32>(in.position, 1.0);
    out.world_position = in.position;
    out.normal = in.normal;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let light = normalize(terrain.light_direction.xyz);
    let elevation = clamp(in.world_position.y / max(terrain.params.w, 0.001), 0.0, 1.0);

    // Fixed diagnostic palette: only elevation and slope drive color, independently of game materials.
    let low = vec3<f32>(0.028, 0.105, 0.050);
    let middle = vec3<f32>(0.235, 0.155, 0.080);
    let high = vec3<f32>(0.62, 0.69, 0.78);
    var albedo = mix(low, middle, smoothstep(0.08, 0.52, elevation));
    albedo = mix(albedo, high, smoothstep(0.62, 0.94, elevation));
    let rock = vec3<f32>(0.18, 0.20, 0.23);
    albedo = mix(albedo, rock, smoothstep(0.10, 0.36, 1.0 - normal.y) * 0.82);

    let direct = max(dot(normal, light), 0.0);
    let sky_fill = mix(vec3<f32>(0.16, 0.20, 0.27), vec3<f32>(0.46, 0.55, 0.68), normal.y * 0.5 + 0.5);
    var color = albedo * (sky_fill * 0.82 + vec3<f32>(1.0, 0.87, 0.68) * direct * 1.24);

    let distance = length(in.world_position - terrain.camera_position.xyz);
    let fog = smoothstep(terrain.params.x, terrain.params.y, distance) * 0.65;
    color = mix(color, terrain.fog_color.rgb, fog);
    color = vec3<f32>(1.0) - exp(-color * terrain.params.z);
    return vec4<f32>(color, 1.0);
}
