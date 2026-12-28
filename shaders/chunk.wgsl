// 区块渲染：顶点定点压缩 + 每聚簇原点 uniform
//
// 顶点只有 12 字节：
//   @location(0) 局部坐标（Uint16x4，方块单位）
//   @location(1) 打包字段（面序号 / AO 档 / 贴图层 / 面积）
//
// 世界坐标 = 局部坐标 + 聚簇原点（@group(2) 的 uniform）
// 默认立方体按世界坐标投影，Blender 网格从共享角点表读取 UV 与切线。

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
    glass: u32,
};
@group(1) @binding(2) var normal_height: texture_2d_array<f32>;
@group(1) @binding(3) var surface_params: texture_2d_array<f32>;
@group(1) @binding(4) var<storage, read> face_materials: array<MaterialFace>;
@group(1) @binding(5) var block_linear_sampler: sampler;
struct ModelCorner {
    position_u: vec4<f32>,
    normal_v: vec4<f32>,
    tangent: vec4<f32>,
    slot: vec4<u32>,
};
@group(1) @binding(6) var<storage, read> model_corners: array<ModelCorner>;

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
    @location(12) @interpolate(flat) emission_gain: f32,
    @location(13) @interpolate(flat) tangent: vec4<f32>,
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

struct ModelPose {
    key: vec4<i32>,
    rotation: vec4<f32>,
    offset_emission: vec4<f32>,
};
@group(1) @binding(7) var<storage, read> model_poses: array<ModelPose>;
@group(1) @binding(8) var emissive_textures: texture_2d_array<f32>;

fn pose_for(cell: vec3<i32>, packed: u32, node: u32) -> ModelPose {
    let state = (packed >> 8u) & 0xffffu;
    let key = vec4<i32>(cell, i32((state << 8u) | node));
    let header = model_poses[0].key;
    var lo = header.x;
    var hi = lo + header.y;
    // Rust BTreeMap order is lexicographic in cell, state and node. Empty by default.
    while lo < hi {
        let mid = (lo + hi) / 2;
        let k = model_poses[mid].key;
        if all(k == key) { return model_poses[mid]; }
        let less = k.x < key.x || (k.x == key.x && (k.y < key.y ||
            (k.y == key.y && (k.z < key.z || (k.z == key.z && k.w < key.w)))));
        if less { lo = mid + 1; } else { hi = mid; }
    }
    return model_poses[1u + state];
}

fn rotate_model(q: vec4<f32>, p: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, p);
    return p + q.w * t + cross(q.xyz, t);
}

fn mesh_corner(in: VertexInput) -> ModelCorner {
    let index = (in.local_pos.w & 0x3fffu) | ((in.packed >> 24u) << 14u);
    return model_corners[index];
}

// 轴对齐的法线在整张面上不变，冷暖光照在顶点阶段算一次。
@vertex
fn vs_main(in: VertexInput, @builtin(instance_index) instance_index: u32) -> VertexOutput {
    var out: VertexOutput;

    let mesh = (in.local_pos.w & 0xc000u) == 0xc000u;
    let face = select(in.packed & 7u, 0u, mesh);
    let ao_level = select((in.packed >> 3u) & 0x7u, 4u, mesh);
    var material: MaterialFace;
    var area = (in.packed >> 24u) & 0xFFu;

    // 局部整数坐标 → 世界整数坐标 → 相对相机锚点的渲染坐标。
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    var offset = vec3<f32>(0.0);
    var normal = face_normal(face);
    out.tangent = vec4<f32>(0.0);
    out.emission_gain = f32(1u - ((in.packed >> 6u) & 1u));
    if mesh {
        let corner = mesh_corner(in);
        let pose = pose_for(world_i, in.packed, corner.slot.y);
        offset = rotate_model(pose.rotation, corner.position_u.xyz) + pose.offset_emission.xyz;
        normal = rotate_model(pose.rotation, corner.normal_v.xyz);
        out.tangent = vec4<f32>(rotate_model(pose.rotation, corner.tangent.xyz), corner.tangent.w);
        out.uv = vec2<f32>(corner.position_u.w, corner.normal_v.w);
        material = face_materials[corner.slot.x];
        out.emission_gain = pose.offset_emission.w;
        area = 1u;
    } else {
        material = material_for(in.packed, face);
        out.uv = face_uv_int(face, world_i);
    }
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz) + offset;

    out.clip_position = globals.view_proj * vec4<f32>(world, 1.0);
    if globals.snapshot_face_camera.w > 0.5
        && dot(normal, globals.snapshot_face_camera.xyz - world) <= 0.0
    {
        // F4 快照固定源提交帧的背面结果；游离相机只改变观察矩阵。
        out.clip_position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.normal = normal;
    out.ao = f32(ao_level) * 0.25;
    out.layer = material.layer;
    out.fallback = material.fallback;
    out.forest_coverage = select(f32(in.local_pos.w) / 255.0, 0.0, (in.local_pos.w & 0x8000u) != 0u);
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
    let mesh = (in.local_pos.w & 0xc000u) == 0xc000u;
    let face = select(in.packed & 7u, 0u, mesh);
    var material: MaterialFace;
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    var offset = vec3<f32>(0.0);
    var out: ShadowVertexOutput;
    if mesh {
        let corner = mesh_corner(in);
        let pose = pose_for(world_i, in.packed, corner.slot.y);
        offset = rotate_model(pose.rotation, corner.position_u.xyz) + pose.offset_emission.xyz;
        out.uv = vec2<f32>(corner.position_u.w, corner.normal_v.w);
        material = face_materials[corner.slot.x];
    } else {
        material = material_for(in.packed, face);
        out.uv = face_uv_int(face, world_i);
    }
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz) + offset;
    out.position = cascade_matrix.view_proj * vec4<f32>(world, 1.0);
    out.layer = material.layer;
    // Glass has a separate volumetric transmission path, even with opaque artwork.
    if material.glass != 0u { out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0); }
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
