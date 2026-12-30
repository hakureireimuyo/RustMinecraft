use super::layout::{Field, Layout};

pub(super) const STRIDE: usize = 1 + 3 * 112;

fn replace_once(source: &mut String, old: &str, new: &str) -> Result<(), String> {
    if source.matches(old).count() != 1 {
        return Err(format!(
            "光照着色器的 `{old}` 已变化，请核对工位与游戏的寻址契约"
        ));
    }
    *source = source.replace(old, new);
    Ok(())
}

pub(super) fn source(field: Field, layout: Layout, trace: bool) -> Result<String, String> {
    // Same modules as the game's compute probes. Do not maintain another copy of DDA.
    let mut source = concat!(
        include_str!("../../../shaders/lighting.wgsl"),
        include_str!("../../../shaders/transmission.wgsl"),
        include_str!("../../../shaders/local_lights.wgsl"),
        include_str!("layout.wgsl"),
    )
    .to_string();
    for binding in [3, 4] {
        replace_once(
            &mut source,
            &format!("@group(3) @binding({binding})"),
            &format!("@group(0) @binding({binding})"),
        )?;
    }
    let call = match field {
        Field::Local => {
            let original = "(page * 256 + column) * (2 * size) + cell.y / 8";
            let word = match layout {
                Layout::Linear => original,
                Layout::Brick => "brick_word(cell, page)",
                Layout::Morton => "morton_word(cell, page)",
            };
            let index = if trace {
                format!("observe(cell, u32({word}))")
            } else {
                word.to_owned()
            };
            replace_once(
                &mut source,
                &format!("local_grid.masks[{original}]"),
                &format!("local_grid.masks[{index}]"),
            )?;
            "vec4<f32>(local_transmission(r.start.xyz, r.end_point.xyz), 1.0)"
        }
        Field::Sun => {
            let original = "u32((cell.y * side + cell.z) * side + cell.x)";
            let index = match layout {
                Layout::Linear => original,
                Layout::Brick => "brick_cell(cell)",
                Layout::Morton => "morton_cell(cell)",
            };
            replace_once(&mut source, original, index)?;
            if trace {
                replace_once(
                    &mut source,
                    "glass.cells[index / 10u]",
                    "glass.cells[observe(cell, index / 10u)]",
                )?;
            }
            "glass_transmission(r.start.xyz, r.end_point.xyz)"
        }
    };
    if trace {
        source.push_str(include_str!("trace.wgsl"));
    }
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
    Ok(source)
}
