// Per invocation; only the diagnostic fragment entry exports these values.
struct Work {
    candidates: u32,
    eligible: u32,
    traced: u32,
    local_reads: u32,
    word_reads: u32,
    last_tile: vec3<i32>,
    loaded: bool,
    bad_load: bool,
    ray_reads: u32,
    blocked: u32,
    filtered: u32,
    lengths: vec4<u32>,
    sun_traced: u32,
    sun_reads: u32,
};
var<private> work: Work;

fn on_span(count: u32) { work.candidates = count; }
fn on_eligible() { work.eligible += 1u; }
fn on_local_word() {
    work.word_reads += 1u;
    work.loaded = true;
}
fn on_local_read(cell: vec3<i32>, mask: u32) {
    if LOCAL_WORD_CACHE {
        let tile = cell / WORD_EXTENT;
        let expected = work.ray_reads == 0u || any(tile != work.last_tile);
        work.bad_load = work.bad_load || (expected != work.loaded);
        work.last_tile = tile;
        work.loaded = false;
    }
    observe_local_cell(cell, mask);
    work.local_reads += 1u;
    work.ray_reads += 1u;
}
fn on_local_trace(transmission: vec3<f32>) {
    finish_local_ray(transmission, work.ray_reads);
    work.traced += 1u;
    if all(transmission == vec3<f32>(0.0)) {
        work.blocked += 1u;
    } else if any(transmission < vec3<f32>(1.0)) {
        work.filtered += 1u;
    }
    // 0, 1-4, ..., 21-24, 25+. At most 64 rays per pixel, so two bins fit in a u16.
    let bin = min((work.ray_reads + 3u) / 4u, 7u);
    work.lengths[bin % 4u] += 1u << (8u * (bin / 4u));
    work.ray_reads = 0u;
}
fn on_sun_trace() { work.sun_traced = 1u; }
fn on_sun_read() { work.sun_reads += 1u; }

// Depth testing keeps all three outputs from the same nearest opaque sample.
struct Counters {
    @location(0) local: vec4<u32>,
    @location(1) other: vec4<u32>,
    @location(2) lengths: vec4<u32>,
};

fn collect_metrics(s: Surface) -> Counters {
    let l = evaluate(s);
    var flags = 1u;
    if any(l.local > vec3<f32>(0.0)) { flags |= 2u; }
    if any(l.filter_rgb < vec3<f32>(1.0)) { flags |= 4u; }
    if l.visibility < 1.0 { flags |= 8u; }
    if any(l.direct > vec3<f32>(0.0)) { flags |= 16u; }
    flags |= work.sun_traced << 5u;
    if work.bad_load { flags |= 64u; }
    let outcomes = work.blocked | (work.filtered << 8u);
    return Counters(vec4<u32>(work.candidates, work.eligible, work.traced, work.local_reads),
                    vec4<u32>(outcomes, work.word_reads, work.sun_reads, flags), work.lengths);
}

@fragment
fn fs_work(s: Surface) -> Counters {
    return collect_metrics(s);
}
