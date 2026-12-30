use super::core;
use super::layout::{Field, Layout};

pub(super) const STRIDE: usize = 1 + 3 * 112;

pub(super) fn common(local: Layout, sun: Layout, count: bool, trace: bool) -> String {
    let mut source = core::layout::addressing(local, sun);
    source.push_str(include_str!("shaders/globals.wgsl"));
    source.push_str(if count {
        include_str!("shaders/metrics.wgsl")
    } else {
        core::NO_METRICS
    });
    source.push_str(if trace {
        include_str!("trace.wgsl")
    } else {
        core::NO_TRACE
    });
    source.push_str(core::VOLUMES);
    source
}

pub(super) fn source(field: Field, layout: Layout, trace: bool) -> String {
    let mut source = common(layout, layout, false, trace);
    let call = match field {
        Field::Local => "vec4<f32>(local_transmission(r.start.xyz, r.end_point.xyz), 1.0)",
        Field::Sun => "glass_transmission(r.start.xyz, r.end_point.xyz)",
    };
    let begin = if trace {
        format!("base = id.x * {STRIDE}u;")
    } else {
        String::new()
    };
    let end = if trace {
        "visits[base] = vec2<u32>(hits, 0u);"
    } else {
        ""
    };
    source.push_str(&format!(
        r#"
struct Ray {{ start: vec4<f32>, end_point: vec4<f32> }};
@group(0) @binding(1) var<storage, read> rays: array<Ray>;
@group(0) @binding(2) var<storage, read_write> results: array<vec4<f32>>;
@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
    if id.x >= arrayLength(&rays) {{ return; }}
    let r = rays[id.x];
    {begin}
    results[id.x] = {call};
    {end}
}}
"#
    ));
    source
}
