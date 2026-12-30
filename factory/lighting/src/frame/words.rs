//! The four variants may differ in mask loads, but not in any DDA or pixel result.
use std::fmt::Write;

use super::metrics::Counters;
use super::{Gpu, Inputs, Options, Stats, counters, picture_from};
use crate::layout::{Field, WORD_VARIANTS};

fn compare_counts(reference: &Counters, actual: &Counters) -> Result<(), String> {
    if actual.local.len() != reference.local.len() {
        return Err("诊断帧尺寸不一致".into());
    }
    for i in 0..reference.local.len() {
        let other = |frame: &Counters| {
            let [outcomes, _, sun_reads, flags] = frame.other[i];
            [outcomes, sun_reads, flags]
        };
        if actual.local[i] != reference.local[i]
            || actual.lengths[i] != reference.lengths[i]
            || other(actual) != other(reference)
        {
            return Err(format!("逐像素光照计数与 A 组不一致：pixel={i}"));
        }
    }
    Ok(())
}

pub(super) fn compare_pixels(
    opts: &Options,
    reference: &[u8],
    actual: &[u8],
) -> Result<(), String> {
    if actual.len() != reference.len() {
        return Err("彩色帧尺寸不一致".into());
    }
    if let Some(byte) = actual.iter().zip(reference).position(|(a, b)| a != b) {
        let pixel = byte as u32 / 4;
        return Err(format!(
            "lighting capture {}: pixel=({}, {}) byte={} expected={} actual={}",
            opts.replay(),
            pixel % opts.size[0],
            pixel / opts.size[0],
            byte % 4,
            reference[byte],
            actual[byte]
        ));
    }
    Ok(())
}

pub(super) fn compare(
    gpu: &Gpu,
    opts: &Options,
    inputs: &Inputs,
    baseline: &Counters,
    stats: &Stats,
) -> Result<String, String> {
    let reference = picture_from(gpu, inputs, opts)?;
    let mut report = format!(
        "frame {} | local masks={} B | voxel_reads={} | logical u32 loads\n",
        opts.scene,
        Field::Local.words() * 4,
        stats.local_reads
    );
    let mut row = |label: &str, variant: &Options, data: &Inputs, s: &Stats| {
        writeln!(
            report,
            "  {label} | {} | {} | CPU local_pack={:.4} ms",
            variant.word_args(),
            s.words(),
            data.volumes.local_pack_time.as_secs_f64() * 1e3
        )
        .unwrap();
    };
    row("A", opts, inputs, stats);
    for &(label, layout, cache) in &WORD_VARIANTS[1..] {
        let variant = opts.with_words(layout, cache);
        let data = Inputs::build(&variant);
        let observed = counters(gpu, &data, &variant)?;
        let err = |e| format!("lighting inspect {}: {e}", variant.replay());
        let s = observed.totals(cache).map_err(err)?;
        compare_counts(baseline, &observed).map_err(err)?;
        compare_pixels(&variant, &reference, &picture_from(gpu, &data, &variant)?)?;
        row(label, &variant, &data, &s);
    }
    report.push_str("  words A/B/C/D identical | per-pixel DDA counts and final RGBA8\n");
    Ok(report)
}

#[cfg(test)]
#[test]
fn comparison_ignores_load_count_only_and_reports_the_first_pixel() {
    let sample = |words| Counters {
        local: vec![[1, 1, 1, 2]; 2],
        other: vec![[0, words, 0, 1]; 2],
        lengths: vec![[0, 1, 0, 0]; 2],
        audit: None,
    };
    let reference = sample(2);
    let mut actual = sample(1);
    compare_counts(&reference, &actual).unwrap();
    actual.other[1][0] = 1;
    assert!(
        compare_counts(&reference, &actual)
            .unwrap_err()
            .contains("pixel=1")
    );
    let mut pixels = [0; 8];
    pixels[6] = 1;
    let err = compare_pixels(&Options::preset("walls"), &[0; 8], &pixels).unwrap_err();
    assert!(err.contains("pixel=(1, 0) byte=2"));
}
