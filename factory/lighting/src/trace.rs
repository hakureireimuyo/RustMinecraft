//! Address footprints, not a cache simulator. No assumption about cache residency.

use std::fmt::Write;

use super::{
    layout::{Field, Layout},
    shader::STRIDE,
};

fn cell(key: u32) -> [usize; 3] {
    [key & 255, (key >> 8) & 255, key >> 16].map(|v| v as usize)
}

fn visits(ray: &[[u32; 2]]) -> &[[u32; 2]] {
    &ray[1..][..ray[0][0] as usize]
}

pub(super) fn report(
    field: Field,
    layout: Layout,
    log: &[[u32; 2]],
    reference: Option<&[[u32; 2]]>,
    probe: Option<usize>,
) -> Result<String, String> {
    let mut reads = 0;
    let mut lines = 0;
    let mut sectors = 0;
    let mut blocks = Vec::new();
    let mut detail = String::new();
    // Assume the binding (not the mask array) starts at a 64-byte boundary.
    let byte_offset = |word: u32| (field.data_start() + word as usize) * 4;
    for (i, row) in log.chunks_exact(STRIDE).enumerate() {
        if row[0][0] as usize >= STRIDE {
            return Err(format!("{layout:?} ray={i} 访问序列超出探针容量"));
        }
        let path = visits(row);
        if let Some(baseline) = reference {
            let expected = visits(&baseline[i * STRIDE..]);
            if path.len() != expected.len() {
                return Err(format!(
                    "{layout:?} ray={i} 读取次数 {} != {}",
                    path.len(),
                    expected.len()
                ));
            }
            for (step, (a, b)) in path.iter().zip(expected).enumerate() {
                if a[0] != b[0] {
                    return Err(format!(
                        "{layout:?} ray={i} step={step} 格子 {:?} != {:?}",
                        cell(a[0]),
                        cell(b[0])
                    ));
                }
            }
        }
        reads += path.len();
        blocks.clear();
        for (step, &[key, word]) in path.iter().enumerate() {
            let p = cell(key);
            let (expected, shift) = field.packing(layout).address(p);
            if word as usize != expected || expected >= field.words() {
                return Err(format!(
                    "{layout:?} ray={i} step={step} {p:?} GPU word={word}, CPU word={expected}"
                ));
            }
            blocks.push(byte_offset(word) / 64);
            if probe == Some(i) {
                writeln!(
                    detail,
                    "    {step:3} {p:?} byte={} bit={shift}",
                    byte_offset(word)
                )
                .unwrap();
            }
        }
        blocks.sort_unstable();
        blocks.dedup();
        lines += blocks.len();
    }
    // Compare the nth load of 32 consecutive rays, ignoring lanes that already stopped.
    for group in log.chunks(STRIDE * 32) {
        let rays = group.chunks_exact(STRIDE).map(visits).collect::<Vec<_>>();
        for step in 0..rays.iter().map(|r| r.len()).max().unwrap_or_default() {
            blocks.clear();
            for ray in &rays {
                if let Some(&[_, word]) = ray.get(step) {
                    blocks.push(byte_offset(word) / 32);
                }
            }
            blocks.sort_unstable();
            blocks.dedup();
            sectors += blocks.len();
        }
    }
    let n = (log.len() / STRIDE) as f64;
    Ok(format!(
        "  {layout:?} reads={reads} distinct64/ray={:.3} grouped32/ray={:.3}\n{detail}",
        lines as f64 / n,
        sectors as f64 / n,
    ))
}
