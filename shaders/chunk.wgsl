// 区块渲染：顶点定点压缩 + 每聚簇原点 uniform
//
// 顶点只有 12 字节：
//   @location(0) 局部坐标（Uint16x4，方块单位）
//   @location(1) 打包字段（面序号 / AO 档 / 贴图层 / 面积）
//
// 世界坐标 = 局部坐标 + 聚簇原点（@group(2) 的 uniform）
// 法线和 UV 都不再存储，而是从「面序号 + 世界坐标」推导出来。

@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sampler: sampler;

// 每个可绘制批次一个（xyz = 世界整数原点，w 保留）；用实例索引索引只读 storage buffer。
struct ClusterOrigin {
    origin: vec4<i32>,
};

@group(2) @binding(0) var<storage, read> cluster_origins: array<ClusterOrigin>;
struct MaterialFace {
    layer: u32,
    resolution: u32,
    height: u32,
    normal_ao: u32,
    fallback: u32,
};
@group(1) @binding(2) var normal_height: texture_2d_array<f32>;
@group(1) @binding(3) var surface_params: texture_2d_array<f32>;
@group(1) @binding(4) var<storage, read> face_materials: array<MaterialFace>;
@group(1) @binding(5) var block_linear_sampler: sampler;

const ALPHA_CUTOFF: f32 = 0.5;

struct CascadeMatrix {
    view_proj: mat4x4<f32>,
};
@group(3) @binding(0) var<uniform> cascade_matrix: CascadeMatrix;

fn material_for(packed: u32, face: u32) -> MaterialFace {
    let block = (packed >> 8u) & 0xffffu;
    return face_materials[block * 6u + face];
}

struct VertexInput {
    @location(0) local_pos: vec4<u32>,
    @location(1) packed: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) uv: vec2<f32>,
    @location(2) ao: f32,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(perspective, centroid) world_pos: vec3<f32>,
    @location(5) area: f32,
    @location(6) @interpolate(flat) sky_light: vec3<f32>,
    @location(7) @interpolate(flat) sun_light: vec3<f32>,
    @location(8) @interpolate(flat) face_info: vec4<u32>, // face, native size, height present, normal/AO present
    @location(9) @interpolate(flat) world_i: vec3<i32>,
    @location(10) @interpolate(flat) fallback: u32,
    @location(11) @interpolate(flat) forest_coverage: f32,
};

// 面序号 → 法线（顺序必须和 Rust 侧 FACES 一致）
fn face_normal(f: u32) -> vec3<f32> {
    switch f {
        case 0u: { return vec3<f32>(1.0, 0.0, 0.0); }
        case 1u: { return vec3<f32>(-1.0, 0.0, 0.0); }
        case 2u: { return vec3<f32>(0.0, 1.0, 0.0); }
        case 3u: { return vec3<f32>(0.0, -1.0, 0.0); }
        case 4u: { return vec3<f32>(0.0, 0.0, 1.0); }
        default: { return vec3<f32>(0.0, 0.0, -1.0); }
    }
}

// 面序号 + 世界整数坐标 → 贴图 UV；相移不随相机锚点变化。
fn face_uv_int(f: u32, p: vec3<i32>) -> vec2<f32> {
    return face_uv(f, vec3<f32>(f32(p.x), f32(p.y), f32(p.z)));
}

// 面序号 + 世界坐标 → 贴图 UV（按方块平铺，配合 Repeat）
fn face_uv(f: u32, p: vec3<f32>) -> vec2<f32> {
    switch f {
        case 0u: { return vec2<f32>(-p.z, -p.y); }
        case 1u: { return vec2<f32>(p.z, -p.y); }
        case 2u: { return vec2<f32>(p.x, p.z); }
        case 3u: { return vec2<f32>(p.x, -p.z); }
        case 4u: { return vec2<f32>(p.x, -p.y); }
        default: { return vec2<f32>(-p.x, -p.y); }
    }
}

// 轴对齐的法线在整张面上不变，冷暖光照在顶点阶段算一次。
@vertex
fn vs_main(in: VertexInput, @builtin(instance_index) instance_index: u32) -> VertexOutput {
    var out: VertexOutput;

    let face = (in.packed >> 0u) & 0x7u;
    let ao_level = (in.packed >> 3u) & 0x7u;
    let material = material_for(in.packed, face);
    let area = (in.packed >> 24u) & 0xFFu;

    // 局部整数坐标 → 世界整数坐标 → 相对相机锚点的渲染坐标。
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz);

    let normal = face_normal(face);
    out.clip_position = globals.view_proj * vec4<f32>(world, 1.0);
    if globals.snapshot_face_camera.w > 0.5
        && dot(normal, globals.snapshot_face_camera.xyz - world) <= 0.0
    {
        // F4 快照固定源提交帧的背面结果；游离相机只改变观察矩阵。
        out.clip_position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.normal = normal;
    out.uv = face_uv_int(face, world_i);
    out.ao = f32(ao_level) * 0.25;
    out.layer = material.layer;
    out.fallback = material.fallback;
    out.forest_coverage = f32(in.local_pos.w) / 255.0;
    out.world_pos = world;
    out.world_i = world_i;
    out.area = f32(area);
    out.face_info = vec4<u32>(face, material.resolution, material.height, material.normal_ao);
    if globals.material_flags.z != 0u {
        out.sky_light = ambient_light(normal, 1.0);
        out.sun_light = direct_light(normal);
    }
    return out;
}

// 固定面明暗：顶 1.0 / 底 0.5 / ±Z 0.8 / ±X 0.6
fn face_shade(n: vec3<f32>) -> f32 {
    let top = max(n.y, 0.0) * 1.0;
    let bottom = max(-n.y, 0.0) * 0.5;
    let sides_z = abs(n.z) * 0.8;
    let sides_x = abs(n.x) * 0.6;
    return top + bottom + sides_z + sides_x;
}

@vertex
fn vs_shadow(in: VertexInput, @builtin(instance_index) instance_index: u32) -> ShadowVertexOutput {
    let face = (in.packed >> 0u) & 0x7u;
    let material = material_for(in.packed, face);
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz);
    var out: ShadowVertexOutput;
    out.position = cascade_matrix.view_proj * vec4<f32>(world, 1.0);
    out.uv = face_uv_int(face, world_i);
    out.layer = material.layer;
    return out;
}

struct ShadowVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
};

@fragment
fn fs_shadow(in: ShadowVertexOutput) {
    let alpha = textureSample(block_textures, block_sampler, in.uv, in.layer).a;
    if alpha < ALPHA_CUTOFF {
        discard;
    }
}

struct SkyVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vertex_index: u32) -> SkyVertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: SkyVertexOutput;
    out.position = vec4<f32>(positions[vertex_index], 1.0, 1.0);
    out.uv = positions[vertex_index] * vec2<f32>(0.5, -0.5) + 0.5;
    return out;
}

// 星点：把方向映射到立方体的 6 个面，再在面内切空间里取网格。
// 旧实现用 1/y 平面投影，低空会把格子拉得极细，转视角时星点会闪。
fn star_field(ray: vec3<f32>) -> vec2<f32> {
    let a = abs(ray);
    var face = 0u;
    var uv: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        uv = ray.yz / max(a.x, 1e-5);
        face = select(1u, 0u, ray.x > 0.0);
    } else if a.y >= a.z {
        uv = ray.xz / max(a.y, 1e-5);
        face = select(3u, 2u, ray.y > 0.0);
    } else {
        uv = ray.xy / max(a.z, 1e-5);
        face = select(5u, 4u, ray.z > 0.0);
    }
    let cells = 30.0;
    let grid = (uv * 0.5 + 0.5) * cells;
    let cell = floor(grid);
    let local = fract(grid);
    let offset = vec2<f32>(f32(face) * 53.0, f32(face) * 17.0);
    let seed = hash21(cell + offset);
    let center = vec2<f32>(
        hash21(cell + offset + vec2<f32>(19.1, 7.7)),
        hash21(cell + offset + vec2<f32>(3.4, 41.3)),
    );
    // 星点只放在格子内部（留出大于半径的边距），跨格时不会被裁掉。
    let inside = step(0.2, center.x) * step(center.x, 0.8)
        * step(0.2, center.y) * step(center.y, 0.8);
    let present = step(0.7, seed);
    let shape = 1.0 - smoothstep(0.03, 0.09, distance(local, center));
    let brightness = mix(0.35, 1.0, hash21(cell + offset + vec2<f32>(7.3, 23.9)));
    return vec2<f32>(present * inside * shape * brightness, seed);
}

// 用单位方向的弦长近似小角距。日出日落放大日轮是刻意的风格化，
// 但放大后半径仍不超过白天的两倍多，避免遮住大半天际。
fn solar_disc(sky: vec3<f32>, ray: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let low = 1.0 - smoothstep(0.0, 0.55, sun.y);
    let radius = mix(0.0145, 0.032, low);
    let angle = length(ray - sun);
    // 屏幕上一像素的抗锯齿宽度随距离自然变化；低角度只保留一圈薄半影，
    // 不再用固定的大角度模糊把整个日轮化成光斑。
    let edge = max(fwidth(angle) * 0.5 + 0.00001, radius * 0.20 * low);
    let disc = 1.0 - smoothstep(radius - edge, radius + edge, angle);
    let visible = smoothstep(-0.008, 0.008, ray.y) * smoothstep(-0.075, 0.0, sun.y);
    let white = vec3<f32>(7.0);
    let orange = vec3<f32>(3.8, 0.30, 0.038);
    let color = mix(orange, white, smoothstep(0.15, 0.70, sun.y));
    let halo = exp(-abs(angle - radius) * 22.0) * low;
    let glow = vec3<f32>(0.48, 0.095, 0.012) * halo;
    return mix(sky, mix(sky + glow, color, disc), visible);
}

fn sky_ray(uv: vec2<f32>) -> vec3<f32> {
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let world = globals.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    return normalize(world.xyz / world.w - globals.camera_pos_far.xyz);
}

// 方块云贴在地形之后直接预乘叠加；不透明地形深度同时截断云层和谷雾。
@fragment
fn fs_clouds(in: SkyVertexOutput) -> @location(0) vec4<f32> {
    let depth = textureLoad(opaque_depth, vec2<i32>(in.uv * globals.sky_params.xy), 0);
    let ndc = in.uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let world = globals.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    let delta = world.xyz / max(world.w, 0.000001) - globals.camera_pos_far.xyz;
    let ray = normalize(delta);
    let dist = select(length(delta), 24000.0, depth >= 1.0);
    var layer = block_clouds(ray, dist);
    layer = mix(layer, vec4<f32>(0.0, 0.0, 0.0, 1.0), globals.fog.w);
    layer = valley_fog(layer, ray, dist);
    return vec4<f32>(layer.rgb, 1.0 - layer.a);
}

// 中层三维云体的实例化方盒。实例缓冲区由 CPU 云场模型生成；这里只负责空间变换和着色。
struct CloudInstanceInput {
    @location(0) center_half_x: vec4<f32>,
    @location(1) half_yz_kind: vec4<f32>,
    @location(2) density_tone: vec4<f32>,
};

struct CloudVolumeOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) kind: f32,
    @location(3) @interpolate(flat) density: f32,
    @location(4) @interpolate(flat) tone: f32,
};

const CLOUD_CUBE_SIGNS = array<vec3<f32>, 36>(
    vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, -1.0),
    vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, 1.0),
    vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(-1.0, -1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, 1.0, -1.0), vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(1.0, -1.0, 1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(-1.0, 1.0, -1.0), vec3<f32>(-1.0, -1.0, -1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(-1.0, 1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0), vec3<f32>(1.0, 1.0, -1.0),
);

const CLOUD_CUBE_NORMALS = array<vec3<f32>, 6>(
    vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0),
);

@vertex
fn vs_cloud_volume(@builtin(vertex_index) vertex: u32, instance: CloudInstanceInput) -> CloudVolumeOutput {
    let face = vertex / 6u;
    let center = vec3<f32>(instance.center_half_x.x, instance.center_half_x.y - f32(globals.camera_anchor.y),
        instance.center_half_x.z);
    let half = vec3<f32>(instance.center_half_x.w, instance.half_yz_kind.x, instance.half_yz_kind.y);
    let local = CLOUD_CUBE_SIGNS[vertex] * half;
    let world_pos = center + local;
    var out: CloudVolumeOutput;
    out.position = globals.view_proj * vec4<f32>(world_pos, 1.0);
    out.world_pos = world_pos;
    out.normal = CLOUD_CUBE_NORMALS[face];
    out.kind = instance.half_yz_kind.z;
    out.density = instance.density_tone.x;
    out.tone = instance.density_tone.y;
    return out;
}

@fragment
fn fs_cloud_volume(in: CloudVolumeOutput) -> @location(0) vec4<f32> {
    // 不透明地形已被解析到单采样 HDR 目标；深度从既有场景深度读取，云盒无需额外深度缓冲。
    let terrain_depth = textureLoad(opaque_depth, vec2<i32>(in.position.xy), 0);
    if in.position.z >= terrain_depth { discard; }
    let delta = in.world_pos - globals.camera_pos_far.xyz;
    let distance = length(delta);
    let ray = delta / max(distance, 0.0001);
    var lod = 1.0;
    if in.kind < 0.5 {
        lod = 1.0 - smoothstep(450.0, 950.0, distance);
    } else if in.kind < 1.5 {
        lod = 1.0 - smoothstep(850.0, 1900.0, distance);
    } else {
        lod = smoothstep(260.0, 780.0, distance);
    }
    lod *= 1.0 - smoothstep(12000.0, 20000.0, distance);
    if lod <= 0.0 { return vec4<f32>(0.0); }
    let sun_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let facing = max(dot(in.normal.xz, sun_flat), 0.0);
    var face_light = mix(0.72, 0.90, facing);
    if in.normal.y > 0.5 {
        face_light = 1.0;
    } else if in.normal.y < -0.5 {
        face_light = 0.64;
    }
    let grain = 0.94 + 0.12 * in.tone;
    let color = cloud_color(cloud_lighting(ray), face_light, 0.58) * grain;
    let opacity = 0.90 * lod * (0.82 + 0.18 * in.density);
    return vec4<f32>(color * opacity, opacity);
}

@fragment
fn fs_sky(in: SkyVertexOutput) -> @location(0) vec4<f32> {
    if globals.fog.w >= 1.0 {
        return vec4<f32>(haze_color(globals.horizon_color.rgb), 1.0);
    }
    let ray = sky_ray(in.uv);
    let sun = normalize(globals.sun.xyz);
    let night = globals.sky_phase.x;
    if globals.material_flags.z == 0u {
        let sky = mix(globals.horizon_color.rgb, globals.zenith_color.rgb, smoothstep(0.0, 0.8, ray.y));
        // 方形日月共用垂直于日照方向的平面。
        let right = normalize(cross(sun, vec3<f32>(0.0, 0.0, 1.0)));
        let up = cross(right, sun);
        let extent = max(abs(dot(ray, right)), abs(dot(ray, up)));
        let disc = select(vec3<f32>(0.78, 0.85, 1.0), vec3<f32>(1.0, 1.0, 0.88), dot(ray, sun) > 0.0);
        return vec4<f32>(select(sky, disc, extent < 0.045 && ray.y > 0.0), 1.0);
    }
    var color = solar_disc(air_color(ray), ray, sun);

    let moon_dot = dot(ray, -sun);
    let moon_disc = smoothstep(cos(0.014), cos(0.009), moon_dot) * night;
    let moon_halo = pow(max(moon_dot, 0.0), 36.0) * night * 0.12;
    color += vec3<f32>(0.38, 0.50, 0.85) * moon_halo;
    color = mix(color, vec3<f32>(0.72, 0.82, 1.0), moon_disc);

    if ray.y > -0.02 {
        let star = star_field(ray);
        let twinkle = 0.82 + 0.18 * sin(globals.sky_params.z * 1.1 + star.y * 6.28318);
        let horizon_fade = smoothstep(-0.02, 0.10, ray.y);
        color += vec3<f32>(0.64, 0.76, 1.0) * star.x * twinkle * night * horizon_fade;
    }

    return vec4<f32>(haze_color(color), 1.0);
}

// ---------------- 模式 1/2：纯几何 ----------------
@fragment
fn fs_solid(in: VertexOutput) -> @location(0) vec4<f32> {
    let shade = face_shade(normalize(in.normal));
    return vec4<f32>(vec3<f32>(0.8, 0.8, 0.8) * shade, 1.0);
}

// ---------------- 模式 3：AO ----------------
@fragment
fn fs_ao(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(in.ao), 1.0);
}

// ---------------- 模式 4：法线 ----------------
@fragment
fn fs_normal(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(normalize(in.normal) * 0.5 + vec3<f32>(0.5), 1.0);
}

// ---------------- 模式 5：四边形面积热力图 ----------------
@fragment
fn fs_quad_area(in: VertexOutput) -> @location(0) vec4<f32> {
    let t = clamp(in.area / 48.0, 0.0, 1.0);
    let r = clamp(t * 2.0, 0.0, 1.0);
    let g = clamp(2.0 - t * 4.0, 0.0, 1.0) + clamp(t * 4.0 - 2.0, 0.0, 1.0);
    let b = clamp(1.0 - t * 2.0, 0.0, 1.0);
    return vec4<f32>(vec3<f32>(r, g, b) * 0.9, 1.0);
}

// ---------------- 模式 6：区块随机色 ----------------
@fragment
fn fs_chunk_color(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_i.xz;
    let side = vec2<i32>(16);
    let quotient = p / side;
    let remainder = p - quotient * side;
    let cell_i = select(quotient, quotient - vec2<i32>(1), remainder < vec2<i32>(0));
    let cell = vec2<f32>(f32(cell_i.x), f32(cell_i.y));
    let h = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let rgb = vec3<f32>(h, fract(h * 7.31), fract(h * 3.17));
    return vec4<f32>(rgb * 0.55 + 0.2, 1.0);
}
