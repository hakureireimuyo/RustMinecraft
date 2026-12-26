struct PlantGpu {
    position: vec4<f32>,
    color: vec4<f32>,
    motion: vec4<f32>,
};

@group(1) @binding(0) var<storage, read> plants: array<PlantGpu>;

struct VegetationOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec3<f32>,
    @location(1) world_pos: vec3<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VegetationOutput {
    let plant = plants[instance_index];
    let kind = plant.motion.z;
    let represented = max(plant.motion.w, 1.0);
    let proxy_scale = select(1.0, clamp(sqrt(represented), 1.0, 3.0), kind > 1.5);
    let height = plant.position.w;
    let half_width = (0.28 + 0.16 * plant.color.w) * proxy_scale;

    let quad = vertex_index / 6u;
    let corner = vertex_index % 6u;
    let angle = plant.motion.x + select(0.0, 1.5707963, quad == 1u);
    let dir = vec2<f32>(cos(angle), sin(angle));

    var side = -1.0;
    var up = 0.0;
    switch corner {
        case 0u: { side = -1.0; up = 0.0; }
        case 1u: { side = 1.0; up = 0.0; }
        case 2u: { side = 1.0; up = 1.0; }
        case 3u: { side = -1.0; up = 0.0; }
        case 4u: { side = 1.0; up = 1.0; }
        default: { side = -1.0; up = 1.0; }
    }

    let time = globals.sky_params.z;
    let sway = sin(time * 1.7 + plant.motion.y) * 0.12 * height * up;
    let horizontal = dir * (side * half_width + sway);
    let world_abs = plant.position.xyz
        + vec3<f32>(horizontal.x, up * height, horizontal.y);
    let world = world_abs - vec3<f32>(globals.camera_anchor.xyz);

    var out: VegetationOutput;
    out.clip_position = globals.view_proj * vec4<f32>(world, 1.0);
    out.world_pos = world;
    out.color = plant.color.rgb;
    return out;
}

@fragment
fn fs_classic(in: VegetationOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color * classic_brightness(), 1.0);
}

@fragment
fn fs_main(in: VegetationOutput) -> @location(0) vec4<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let dist = distance(globals.camera_pos_far.xyz, in.world_pos);
    let visibility = sun_visibility(in.world_pos, up, dist);
    let transmission = sun_filter(in.world_pos, up, visibility);
    let light = ambient_light(up, glass_fill_visibility(visibility, transmission))
        + direct_light(up) * visibility * transmission
        + local_irradiance(in.world_pos, up, up, dist);
    return vec4<f32>(atmosphere(in.color * light, in.world_pos, dist), 1.0);
}
