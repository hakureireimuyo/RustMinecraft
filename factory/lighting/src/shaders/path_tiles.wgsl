// Observe the reference's actual reads; never advance the ray or provide transmission.
override PATH_EDGE: u32;
@group(0) @binding(5) var<storage, read> tile_bits: array<u32>;

struct PathRay {
    last: u32,
    empty: bool,
    queries: u32,
    empty_tiles: u32,
    saved: u32,
};
var<private> path_ray: PathRay;
var<private> bands: array<vec4<u32>, 3>;
var<private> bad_empty: bool;

fn on_local_segment(origin: vec3<i32>, source: vec3<i32>) {
    path_ray = PathRay();
}

fn observe_local_cell(cell: vec3<i32>, mask: u32) {
    let tile = vec3<u32>(cell) / PATH_EDGE;
    let n = u32(local_grid.origin_size.w) * 16u / PATH_EDGE;
    let key = (tile.y * n + tile.z) * n + tile.x;
    // Cell coordinates are monotone on each axis. A ray cannot re-enter a tile.
    if path_ray.queries == 0u || path_ray.last != key {
        path_ray.last = key;
        path_ray.queries += 1u;
        path_ray.empty = (tile_bits[key / 32u] & (1u << (key % 32u))) == 0u;
        path_ray.empty_tiles += u32(path_ray.empty);
    }
    if path_ray.empty {
        bad_empty = bad_empty || mask != 0u;
        path_ray.saved += 1u;
    }
}

fn finish_local_ray(transmission: vec3<f32>, reads: u32) {
    if reads == 0u { return; }
    let band = min((reads - 1u) / 8u, 2u);
    bands[band] += vec4<u32>(reads, path_ray.queries, path_ray.empty_tiles, path_ray.saved);
}

struct PathCounters {
    @location(0) lengths: vec4<u32>,
    @location(1) short_rays: vec4<u32>,
    @location(2) medium_rays: vec4<u32>,
    @location(3) long_rays: vec4<u32>,
};

@fragment
fn fs_path(s: Surface) -> PathCounters {
    var lengths = collect_metrics(s).lengths;
    // Each byte holds at most 64 rays. Reserve the two high bits for visibility and errors.
    lengths.x |= 128u | select(0u, 32768u, bad_empty);
    return PathCounters(lengths, bands[0], bands[1], bands[2]);
}
