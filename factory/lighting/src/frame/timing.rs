use std::fmt::Write;

use super::options::{Command, Options};
use super::render::Timer;
use super::{Inputs, Renderer};
use crate::{gpu::Gpu, layout::WORD_VARIANTS, rays::percentiles};

// Each pair is one render pass. Report spans including gaps between consecutive passes,
// not the sum of their durations (which would miss synchronization between passes).
fn spans(pairs: &[[u64; 2]], shadows: usize, period: f64) -> Result<[f64; 4], String> {
    let elapsed = |first: usize, last: usize| {
        pairs[last][1].wrapping_sub(pairs[first][0]) as f64 * period / 1e6
    };
    let last = pairs.len() - 1;
    let times = [
        if shadows == 0 {
            0.
        } else {
            elapsed(0, shadows - 1)
        },
        elapsed(shadows, shadows),
        elapsed(shadows + 1, last),
        elapsed(0, last),
    ];
    if times[usize::from(shadows == 0)..]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.)
    {
        return Err("帧时间戳分辨率不足，无法比较耗时".into());
    }
    Ok(times)
}

fn round(gpu: &Gpu, renderer: &Renderer, opts: &Options) -> Result<Vec<[f64; 4]>, String> {
    let (shadows, post) = renderer.pass_counts(opts.refresh);
    let passes = shadows + 1 + post;
    let count = 2 * opts.samples * passes as u32;
    let queries = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("lighting-frame-times"),
        ty: wgpu::QueryType::Timestamp,
        count,
    });
    let buffer = gpu.buffer(count as usize * 8, wgpu::BufferUsages::QUERY_RESOLVE);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let mut timer = Some(Timer {
        queries: &queries,
        next: 0,
    });
    for _ in 0..opts.samples {
        renderer.encode(&mut encoder, opts.refresh, &mut timer);
    }
    debug_assert_eq!(timer.unwrap().next, count);
    encoder.resolve_query_set(&queries, 0..count, &buffer, 0);
    gpu.queue.submit([encoder.finish()]);
    let period = f64::from(gpu.queue.get_timestamp_period());
    gpu.read::<[u64; 2]>(&buffer)?
        .chunks_exact(passes)
        .map(|row| spans(row, shadows, period))
        .collect()
}

struct Trial {
    renderer: Renderer,
    label: String,
    rounds: Vec<[[f64; 3]; 4]>,
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) * 0.5
}

fn report_trial(report: &mut String, trial: &Trial, opts: &Options) {
    let (shadows, _) = trial.renderer.pass_counts(opts.refresh);
    report.push_str(&trial.label);
    let post = if opts.post { "post" } else { "resolve" };
    for (i, name) in ["shadow", "scene", post, "total"].into_iter().enumerate() {
        if i == 0 && shadows == 0 {
            let reason = if trial.renderer.pass_counts(true).0 == 0 {
                "off"
            } else {
                "cached"
            };
            writeln!(report, "  shadow {reason}").unwrap();
            continue;
        }
        let [p50, p95, p99]: [f64; 3] =
            std::array::from_fn(|p| median(trial.rounds.iter().map(|r| r[i][p]).collect()));
        writeln!(report, "  {name} p50={p50:.4} p95={p95:.4} p99={p99:.4}").unwrap();
    }
}

pub(crate) fn bench(args: &[String]) -> Result<(), String> {
    let opts = Options::parse(Command::Bench, args)?;
    let gpu = Gpu::new(true)?;
    let variants = if opts.compare_words {
        WORD_VARIANTS
            .map(|(id, layout, cache)| (id, opts.with_words(layout, cache)))
            .to_vec()
    } else {
        vec![("", opts.clone())]
    };
    let rounds = if opts.compare_words {
        variants.len()
    } else {
        3
    };
    let mut trials = Vec::new();
    let mut report = String::new();
    for (id, variant) in variants {
        let inputs = Inputs::build(&variant);
        if trials.is_empty() {
            report = inputs.report(&gpu, &opts);
        }
        let label = if opts.compare_words {
            format!(
                "{id} | {} | CPU local_pack={:.4} ms\n",
                variant.word_args(),
                inputs.volumes.local_pack_time.as_secs_f64() * 1e3
            )
        } else {
            String::new()
        };
        let renderer = Renderer::new(&gpu, &inputs, &variant, super::Output::Color)?;
        renderer.submit(&gpu); // Warm every pipeline and populate its cached cascades.
        trials.push(Trial {
            renderer,
            label,
            rounds: Vec::with_capacity(rounds),
        });
    }
    // A full rotation gives every variant each position exactly once.
    let n = trials.len();
    for r in 0..rounds {
        for offset in 0..n {
            let trial = &mut trials[(r + offset) % n];
            let samples = round(&gpu, &trial.renderer, &opts)?;
            trial.rounds.push(std::array::from_fn(|i| {
                percentiles(&mut samples.iter().map(|s| s[i]).collect::<Vec<_>>())
            }));
        }
    }
    let refresh = if opts.refresh { "every" } else { "cached" };
    writeln!(report, "GPU frame (ms) | --refresh {refresh} --samples {} | {rounds} rounds | no counters / upload / readback", opts.samples).unwrap();
    for trial in &trials {
        report_trial(&mut report, trial, &opts);
    }
    print!("{report}");
    Ok(())
}

#[cfg(test)]
#[test]
fn round_median_handles_both_single_and_rotating_benches() {
    assert_eq!(median(vec![3., 5., 1.]), 3.);
    assert_eq!(median(vec![12., 2., 6., 4.]), 5.);
}

#[cfg(test)]
#[test]
fn totals_include_gaps_and_cached_frames_have_no_shadow_timestamp() {
    let t = [[1, 3], [5, 7], [9, 15], [16, 20], [25, 30]];
    assert_eq!(spans(&t, 2, 1e6).unwrap(), [6., 6., 14., 29.]);
    assert_eq!(spans(&t[2..], 0, 1e6).unwrap(), [0., 6., 14., 21.]);
    assert!(spans(&[[1, 1], [2, 3]], 0, 1e6).is_err());
}
