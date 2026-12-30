//! Independent ray workloads for isolating traversal costs.

use crate::{
    gpu::{Gpu, Job},
    layout::{Field, Layout, Packing, WORD_VARIANTS},
    scene::{CASES, RAYS, Scene},
    trace,
};
use std::{fmt::Write, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Check,
    Inspect,
    Bench,
}

struct Options {
    case: Option<&'static str>,
    ray: Option<usize>,
    samples: u32,
}

fn parse(mode: Mode, args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        case: None,
        ray: None,
        samples: 15,
    };
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} 缺少参数", pair[0]));
        };
        match flag.as_str() {
            "--case" if value == "all" => options.case = None,
            "--case" => {
                options.case = Some(
                    CASES
                        .into_iter()
                        .find(|&name| name == value)
                        .ok_or_else(|| {
                            format!("未知光照场景 {value}，可选：{}", CASES.join(", "))
                        })?,
                );
            }
            "--ray" if mode == Mode::Inspect => {
                options.ray = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|&i| i < RAYS)
                        .ok_or_else(|| format!("--ray 需要 0..{} 的编号", RAYS - 1))?,
                );
            }
            "--samples" if mode == Mode::Bench => {
                options.samples = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=100).contains(n))
                    .ok_or("--samples 需要 1..100 的整数")?;
            }
            _ => {
                return Err(format!("此光照命令不接受 `{flag}`，请运行 lighting help"));
            }
        }
    }
    if options.ray.is_some() && options.case.is_none() {
        return Err("--ray 需要同时指定 --case".into());
    }
    Ok(options)
}

fn compare(
    scene: &Scene,
    actual: &[[f32; 4]],
    expected: &[[f32; 4]],
    tolerance: f32,
) -> Result<(), String> {
    if actual.len() != scene.rays.len() || actual.len() != expected.len() {
        return Err("射线回读数量不符".into());
    }
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        if a.iter()
            .zip(b)
            .any(|(x, y)| !x.is_finite() || !y.is_finite() || (x - y).abs() > tolerance)
        {
            return Err(format!(
                "ray={i} {:?} actual={a:?} expected={b:?}",
                scene.rays[i]
            ));
        }
    }
    Ok(())
}

pub(crate) fn run(mode: Mode, args: &[String]) -> Result<String, String> {
    let options = parse(mode, args)?;
    let gpu = Gpu::new(mode == Mode::Bench)?;
    let mut out = format!("lighting | {}\n", gpu.description);
    let tracing = mode == Mode::Inspect;
    match mode {
        Mode::Inspect => out.push_str(
            "地址覆盖模型：单射线 64B 去重；每 32 条射线同次读取按 32B 去重；非硬件缓存计数。\n",
        ),
        Mode::Bench => writeln!(
            out,
            "compute pass (us) | 3 rounds x {} samples | no trace / upload / readback",
            options.samples
        )
        .unwrap(),
        Mode::Check => {}
    }
    for field in [Field::Local, Field::Sun] {
        let cases = CASES
            .into_iter()
            .filter(|name| {
                options.case.is_none_or(|case| case == *name)
                    && (field == Field::Sun) == name.starts_with("sun-")
            })
            .collect::<Vec<_>>();
        if cases.is_empty() {
            continue;
        }
        let (probes, expected) = Scene::probes(field);
        let mut kernels = Vec::new();
        for layout in Layout::ALL {
            let pipeline = gpu.pipeline(field.packing(layout), false, tracing)?;
            let job = gpu.job(&pipeline, &probes, &probes.pack(layout), tracing);
            compare(&probes, &gpu.run(&job)?, &expected, 1e-4)
                .map_err(|e| format!("{field:?} 手算对照 {layout:?}: {e}"))?;
            kernels.push((layout, pipeline));
        }
        // The first regular kernel is A. Keep the three-layout address benchmark separate.
        let mut word_kernels = Vec::new();
        if mode == Mode::Check && field == Field::Local {
            for &(label, layout, cache) in &WORD_VARIANTS[1..] {
                let packing = Packing::Local(layout);
                let pipeline = gpu.pipeline(packing, cache, false)?;
                let job = gpu.job(&pipeline, &probes, &packing.pack(&probes.cells), false);
                compare(&probes, &gpu.run(&job)?, &expected, 1e-4)
                    .map_err(|e| format!("局部光 {label} 手算对照: {e}"))?;
                word_kernels.push((label, packing, pipeline));
            }
        }
        let clean = tracing
            .then(|| gpu.pipeline(field.packing(Layout::Linear), false, false))
            .transpose()?;
        writeln!(
            out,
            "{field:?} | {} hand probes x 3 OK | payload={} B",
            expected.len(),
            field.words() * 4
        )
        .unwrap();
        for name in cases {
            let scene = Scene::workload(name);
            let mut baseline = if let Some(pipeline) = &clean {
                let job = gpu.job(pipeline, &scene, &scene.pack(Layout::Linear), false);
                Some(gpu.run(&job)?)
            } else {
                None
            };
            let mut first_trace = None;
            let mut jobs = Vec::new();
            writeln!(out, "{name} | {} rays", scene.rays.len()).unwrap();
            for (layout, pipeline) in &kernels {
                let job = gpu.job(pipeline, &scene, &scene.pack(*layout), tracing);
                let result = gpu.run(&job)?;
                let reference = baseline.get_or_insert_with(|| result.clone());
                compare(&scene, &result, reference, 0.)
                    .map_err(|e| format!("lighting inspect --case {name} | {layout:?}: {e}"))?;
                if tracing {
                    let log = gpu.trace(&job)?;
                    out.push_str(
                        &trace::report(field, *layout, &log, first_trace.as_deref(), options.ray)
                            .map_err(|e| format!("{name}: {e}"))?,
                    );
                    if first_trace.is_none() {
                        first_trace = Some(log);
                    }
                }
                jobs.push(job);
            }
            let result = baseline.unwrap();
            for (label, packing, pipeline) in &word_kernels {
                let job = gpu.job(pipeline, &scene, &packing.pack(&scene.cells), false);
                compare(&scene, &gpu.run(&job)?, &result, 0.)
                    .map_err(|e| format!("lighting check | {name} words {label}: {e}"))?;
            }
            if !word_kernels.is_empty() {
                writeln!(out, "  words A/B/C/D identical | per-ray transmission").unwrap();
            }
            let blocked = result.iter().filter(|v| v[..3] == [0.; 3]).count();
            let clear = result.iter().filter(|v| v[..3] == [1.; 3]).count();
            writeln!(
                out,
                "  3 layouts identical | clear={clear} blocked={blocked} filtered={}",
                result.len() - clear - blocked
            )
            .unwrap();
            if let Some(i) = options.ray {
                writeln!(out, "  ray={i} {:?} result={:?}", scene.rays[i], result[i]).unwrap();
            }
            if mode == Mode::Bench {
                measure(&gpu, &jobs, &scene, options.samples, &mut out)?;
            }
        }
    }
    Ok(out)
}

pub(crate) fn percentiles(samples: &mut [f64]) -> [f64; 3] {
    samples.sort_by(f64::total_cmp);
    [50, 95, 99].map(|p| samples[(samples.len() * p).div_ceil(100) - 1])
}

fn measure(
    gpu: &Gpu,
    jobs: &[Job],
    scene: &Scene,
    samples: u32,
    out: &mut String,
) -> Result<(), String> {
    // Rotate first place so a single layout does not always get the coldest run.
    let mut rounds = [[[0.; 4]; 3]; 3];
    for round in 0..3 {
        for offset in 0..3 {
            let i = (round + offset) % 3;
            let start = Instant::now();
            let packed = std::hint::black_box(scene.pack(Layout::ALL[i]));
            let pack_us = start.elapsed().as_secs_f64() * 1e6;
            drop(packed);
            let [p50, p95, p99] = percentiles(&mut gpu.measure(&jobs[i], samples)?);
            rounds[i][round] = [p50, p95, p99, pack_us];
        }
    }
    for (layout, measurements) in Layout::ALL.into_iter().zip(rounds) {
        let [p50, p95, p99, pack]: [f64; 4] =
            std::array::from_fn(|i| percentiles(&mut measurements.map(|r| r[i]))[0]);
        writeln!(out, "  {layout:?} pass p50={p50:.2} p95={p95:.2} p99={p99:.2} | CPU fixture pack p50={pack:.2} us").unwrap();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
