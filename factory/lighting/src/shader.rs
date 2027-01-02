use super::layout::{Layout, LocalLayout, Packing};
use lighting_core::layout;

pub(super) const STRIDE: usize = 1 + 3 * 112;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Probe {
    None,
    Work,
    Audit,
    Path,
    Trace,
}

pub(super) fn lightmap() -> String {
    [
        include_str!("shaders/globals.wgsl"),
        include_str!("shaders/sky.wgsl"),
        mellow_core::SURFACE,
        include_str!("shaders/lightmap.wgsl"),
    ]
    .concat()
}

pub(super) fn frame(
    local: LocalLayout,
    sun: Layout,
    cache: bool,
    probe: Probe,
    visibility: bool,
) -> String {
    let mut source = common(local, sun, cache, probe, visibility);
    source.push_str(lighting_core::LIGHT);
    source.push_str(
        r#"
fn workstation_sky(ray: vec3<f32>) -> vec3<f32> { return air_color(ray); }
fn workstation_atmosphere(color: vec3<f32>, _world: vec3<f32>, _dist: f32, _channel: u32) -> vec3<f32> {
    return color;
}
"#,
    );
    source.push_str(include_str!("shaders/sky.wgsl"));
    source.push_str(include_str!("shaders/shadow.wgsl"));
    source.push_str(include_str!("shaders/frame.wgsl"));
    source
}

pub(super) fn mellow_frame(
    local: LocalLayout,
    sun: Layout,
    cache: bool,
    visibility: bool,
) -> String {
    let mut source = common(local, sun, cache, Probe::None, visibility);
    source.push_str(&mellow_core::surface_light_shader("globals.eye.xyz"));
    source.push_str(
        r#"
fn workstation_sky(ray: vec3<f32>) -> vec3<f32> {
    let sun = normalize(globals.sun.xyz);
    let low = 1.0 - smoothstep(0.0, 0.55, sun.y);
    let radius = mix(0.0145, 0.030, low);
    let angle = length(ray - sun);
    let edge = max(fwidth(angle) * 0.5 + 0.00001, radius * 0.20 * low);
    let disc = 1.0 - smoothstep(radius - edge, radius + edge, angle);
    let visible = smoothstep(-0.008, 0.008, ray.y) * smoothstep(-0.075, 0.0, sun.y);
    let color = mix(vec3<f32>(3.4, 0.52, 0.07), vec3<f32>(6.5), smoothstep(0.15, 0.70, sun.y));
    let halo = exp(-abs(angle - radius) * 24.0) * low;
    return sky_radiance(ray) + (vec3<f32>(0.42, 0.11, 0.018) * halo + color * disc) * visible;
}
fn workstation_atmosphere(color: vec3<f32>, world: vec3<f32>, dist: f32, channel: u32) -> vec3<f32> {
    if channel != 0u || dist <= 48.0 {
        return color;
    }
    let ray = (world - globals.eye.xyz) / max(dist, 0.0001);
    let transmission = exp(-max(dist - 48.0, 0.0) * 0.0032);
    return mix(air_color(ray), color, transmission);
}
"#,
    );
    source.push_str(include_str!("shaders/sky.wgsl"));
    source.push_str(include_str!("shaders/shadow.wgsl"));
    source.push_str(include_str!("shaders/frame.wgsl"));
    source
}

pub(super) fn mountain() -> String {
    [
        include_str!("shaders/globals.wgsl"),
        lighting_core::LIGHT,
        include_str!("shaders/shadow.wgsl"),
        include_str!("shaders/receiver.wgsl"),
    ]
    .concat()
}

pub(super) fn common(
    local: LocalLayout,
    sun: Layout,
    cache: bool,
    probe: Probe,
    visibility: bool,
) -> String {
    let mut source = layout::addressing(local, sun, cache);
    source.push_str(include_str!("shaders/globals.wgsl"));
    source.push_str(
        "@group(0) @binding(3) var<storage, read> glass: GlassVolume;\n\
         @group(0) @binding(4) var<storage, read> local_grid: LocalGrid;\n",
    );
    if visibility {
        source.push_str(
            "@group(0) @binding(5) var<storage, read> local_visibility: LocalVisibility;\n",
        );
        source.push_str(lighting_core::visibility::WGSL);
    } else {
        source
            .push_str("fn cached_visibility(index: u32, delta: vec3<i32>) -> u32 { return 0u; }\n");
    }
    if matches!(probe, Probe::Work | Probe::Audit | Probe::Path) {
        // Check the load decision geometrically, without reusing the packed address formula.
        source.push_str(match local {
            LocalLayout::Column(_) => "const WORD_EXTENT = vec3<i32>(1, 8, 1);\n",
            LocalLayout::Cube => "const WORD_EXTENT = vec3<i32>(2, 2, 2);\n",
        });
        source.push_str(include_str!("shaders/metrics.wgsl"));
        if probe != Probe::Path {
            source.push_str("fn observe_local_cell(cell: vec3<i32>, mask: u32) {}\n");
        }
        if probe == Probe::Audit {
            source.push_str(lighting_core::occupancy::WGSL);
            source.push_str(include_str!("shaders/audit.wgsl"));
        } else if probe == Probe::Path {
            source.push_str(include_str!("shaders/path_tiles.wgsl"));
        } else {
            source.push_str(
                r#"
fn on_local_segment(origin: vec3<i32>, source: vec3<i32>) {}
fn finish_local_ray(transmission: vec3<f32>, reads: u32) {}
"#,
            );
        }
    } else {
        source.push_str(lighting_core::NO_METRICS);
    }
    source.push_str(if probe == Probe::Trace {
        include_str!("trace.wgsl")
    } else {
        lighting_core::NO_TRACE
    });
    source.push_str(lighting_core::VOLUMES);
    source
}

pub(super) fn source(packing: Packing, cache: bool, trace: bool) -> String {
    let (local, sun, call) = match packing {
        Packing::Local(layout) => (
            layout,
            layout::SUN_LAYOUT,
            "vec4<f32>(local_transmission(r.start.xyz, r.end_point.xyz), 1.0)",
        ),
        Packing::Sun(layout) => (
            layout::LOCAL_LAYOUT,
            layout,
            "glass_transmission(r.start.xyz, r.end_point.xyz)",
        ),
    };
    let mut source = common(
        local,
        sun,
        cache,
        if trace { Probe::Trace } else { Probe::None },
        false,
    );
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
