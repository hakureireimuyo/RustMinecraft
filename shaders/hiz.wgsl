@group(0) @binding(0) var depth: SceneDepth;
@group(0) @binding(1) var<storage, read_write> tiles: array<vec2<f32>>;

@compute @workgroup_size(8, 8)
fn reduce(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(depth);
    let origin = id.xy * 8u;
    if any(origin >= size) { return; }
    var farthest = 0.0;
    var nearest = 1.0;
    for (var y = origin.y; y < min(origin.y + 8u, size.y); y++) {
        for (var x = origin.x; x < min(origin.x + 8u, size.x); x++) {
            // 覆盖不完整的像素不能充当完全遮挡物。
            for (var i = 0; i < SCENE_SAMPLES; i++) {
                let sample_depth = textureLoad(depth, vec2<i32>(i32(x), i32(y)), i);
                nearest = min(nearest, sample_depth);
                farthest = max(farthest, sample_depth);
            }
        }
    }
    tiles[id.y * ((size.x + 7u) / 8u) + id.x] = vec2<f32>(nearest, farthest);
}
