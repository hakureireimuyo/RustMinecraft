use std::fmt::Write;

use super::super::{gpu::Gpu, percentiles};
use super::options::{Command, Options};
use super::render::Timer;
use super::{Inputs, Renderer};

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

pub(crate) fn bench(args: &[String]) -> Result<(), String> {
    let opts = Options::parse(Command::Bench, args)?;
    let gpu = Gpu::new(true)?;
    let inputs = Inputs::build(&opts);
    let renderer = Renderer::new(&gpu, &inputs, &opts, super::Output::Color)?;
    let (shadows, _) = renderer.pass_counts(opts.refresh);
    let refresh = if opts.refresh { "every" } else { "cached" };
    let mut report = inputs.report(&gpu, &opts);
    writeln!(report, "GPU frame (ms) | --refresh {refresh} --samples {} | 3 rounds | no counters / upload / readback", opts.samples).unwrap();
    renderer.submit(&gpu); // Warm pipelines and populate even the cached cascades once.
    let mut rounds = [[[0.; 3]; 4]; 3];
    for result in &mut rounds {
        let samples = round(&gpu, &renderer, &opts)?;
        for (i, stage) in result.iter_mut().enumerate() {
            *stage = percentiles(&mut samples.iter().map(|s| s[i]).collect::<Vec<_>>());
        }
    }
    let post = if opts.post { "post" } else { "resolve" };
    for (i, name) in ["shadow", "scene", post, "total"].into_iter().enumerate() {
        if i == 0 && shadows == 0 {
            let reason = if renderer.pass_counts(true).0 == 0 {
                "off"
            } else {
                "cached"
            };
            writeln!(report, "  shadow {reason}").unwrap();
            continue;
        }
        let [p50, p95, p99]: [f64; 3] =
            std::array::from_fn(|p| percentiles(&mut rounds.map(|r| r[i][p]))[0]);
        writeln!(report, "  {name} p50={p50:.4} p95={p95:.4} p99={p99:.4}").unwrap();
    }
    print!("{report}");
    Ok(())
}

#[cfg(test)]
#[test]
fn totals_include_gaps_and_cached_frames_have_no_shadow_timestamp() {
    let t = [[1, 3], [5, 7], [9, 15], [16, 20], [25, 30]];
    assert_eq!(spans(&t, 2, 1e6).unwrap(), [6., 6., 14., 29.]);
    assert_eq!(spans(&t[2..], 0, 1e6).unwrap(), [0., 6., 14., 21.]);
    assert!(spans(&[[1, 1], [2, 3]], 0, 1e6).is_err());
}
