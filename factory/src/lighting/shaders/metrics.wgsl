// Per invocation; only the diagnostic fragment entry exports these values.
struct Work {
    candidates: u32,
    eligible: u32,
    traced: u32,
    local_reads: u32,
    blocked: u32,
    sun_traced: u32,
    sun_reads: u32,
};
var<private> work: Work;

fn on_span(count: u32) { work.candidates = count; }
fn on_eligible() { work.eligible += 1u; }
fn on_local_read() { work.local_reads += 1u; }
fn on_local_trace(transmission: vec3<f32>) {
    work.traced += 1u;
    if all(transmission == vec3<f32>(0.0)) { work.blocked += 1u; }
}
fn on_sun_trace() { work.sun_traced = 1u; }
fn on_sun_read() { work.sun_reads += 1u; }

// Two integer targets retain the nearest opaque sample, not overdraw or blended layers.
struct Counters {
    @location(0) local: vec4<u32>,
    @location(1) other: vec4<u32>,
};

@fragment
fn fs_work(s: Surface) -> Counters {
    let l = evaluate(s);
    var flags = 1u;
    if any(l.local > vec3<f32>(0.0)) { flags |= 2u; }
    if any(l.filter_rgb < vec3<f32>(1.0)) { flags |= 4u; }
    if l.visibility < 1.0 { flags |= 8u; }
    if any(l.direct > vec3<f32>(0.0)) { flags |= 16u; }
    return Counters(vec4<u32>(work.candidates, work.eligible, work.traced, work.local_reads),
                    vec4<u32>(work.blocked, work.sun_traced, work.sun_reads, flags));
}
