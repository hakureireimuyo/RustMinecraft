@group(0) @binding(5) var<storage, read> local_occupancy: array<vec4<u32>>;
var<private> prediction: Prediction;
var<private> audit: vec4<u32>;

fn on_local_segment(origin: vec3<i32>, source: vec3<i32>) {
    prediction = predict_local(origin, source, local_grid.origin_size.w * 16);
}

// The candidate never supplies the transmission. Compare the full RGB result, not its luminance.
fn finish_local_ray(transmission: vec3<f32>, reads: u32) {
    audit.w += prediction.tile_reads;
    if prediction.outcome == PRECHECK_UNKNOWN {
        audit.y += 1u;
        return;
    }
    let clear = prediction.outcome == PRECHECK_CLEAR;
    audit.x += select(256u, 1u, clear);
    let expected = vec3<f32>(select(0.0, 1.0, clear));
    if any(transmission != expected) {
        audit.y += 256u;
    } else {
        audit.z += reads;
    }
}

struct AuditedCounters {
    @location(0) local: vec4<u32>,
    @location(1) other: vec4<u32>,
    @location(2) lengths: vec4<u32>,
    @location(3) precheck: vec4<u32>,
};

@fragment
fn fs_audit(s: Surface) -> AuditedCounters {
    let counts = collect_metrics(s);
    return AuditedCounters(counts.local, counts.other, counts.lengths, audit);
}
