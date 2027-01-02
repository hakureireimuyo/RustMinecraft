//! The frame workstation owns everything after the input snapshot, including GPU passes.

mod audit;
mod fixtures;
mod lightmap;
mod mesh;
mod metrics;
pub(crate) mod mountain;
mod options;
mod path;
mod post;
mod reference;
mod render;
mod renderer;
mod timing;
mod view;
mod volumes;
mod words;

use std::time::Instant;

use super::gpu::Gpu;
use ::view::{FrameOpts, save_pixels};
pub(crate) use fixtures::SCENES;
use fixtures::{Fixture, LOCAL_SCENES};
use mesh::Mesh;
use metrics::{Heatmap, Stats};
use options::{Analysis, Command, LocalMode, Options};
pub(crate) use options::{CHANNELS, LIGHTMAP_CHANNELS};
use renderer::{Output, Renderer};
pub(crate) use timing::bench;
pub(crate) use view::view;
use volumes::Volumes;

struct Inputs {
    fixture: Fixture,
    mesh: Mesh,
    volumes: Volumes,
    cpu_ms: [f64; 3],
}

impl Inputs {
    fn build(opts: &Options) -> Self {
        let start = Instant::now();
        let fixture = Fixture::new(opts.scene);
        let built = Instant::now();
        let mesh = Mesh::build(&fixture, None);
        let meshed = Instant::now();
        let volumes = Volumes::build(&fixture, opts);
        let mut volume_time = meshed.elapsed();
        if let Some(summary) = &volumes.summary {
            volume_time -= summary.build_time;
        }
        for map in &volumes.path_tiles {
            volume_time -= map.build_time;
        }
        let cpu_ms = [built - start, meshed - built, volume_time].map(|d| d.as_secs_f64() * 1e3);
        Self {
            fixture,
            mesh,
            volumes,
            cpu_ms,
        }
    }

    fn report(&self, gpu: &Gpu, opts: &Options) -> String {
        let v = &self.volumes;
        let [fixture, mesh, volumes] = self.cpu_ms;
        let mut report = format!(
            "lighting | {}\n{}\nblocks={} triangles={} lamps={} glass={} max_lights/section={} dropped_refs={}\nCPU build once (ms) | fixture={fixture:.2} mesh={mesh:.2} volumes+bins={volumes:.2} (local_pack={:.4})\n",
            gpu.description,
            opts.replay(),
            self.fixture.blocks.len(),
            self.mesh.vertices.len() / 3,
            v.lamps,
            v.glass,
            v.max_span,
            v.dropped,
            v.local_pack_time.as_secs_f64() * 1e3
        );
        if let Some(summary) = &v.summary {
            report.push_str(&summary.report());
        }
        if !v.visibility.is_empty() {
            report.push_str(&format!(
                "static visibility | payload={} B CPU build once={:.3} ms (included in volumes+bins)\n",
                v.visibility.len() * 4, v.visibility_time.as_secs_f64() * 1e3
            ));
        }
        report
    }
}

fn counters(gpu: &Gpu, inputs: &Inputs, opts: &Options) -> Result<metrics::Counters, String> {
    let renderer = Renderer::new(gpu, inputs, opts, Output::Work)?;
    renderer.submit(gpu);
    renderer.counters(gpu)
}

fn diagnose(gpu: &Gpu, inputs: &Inputs, opts: &Options) -> Result<Stats, String> {
    counters(gpu, inputs, opts)?
        .totals(opts.word_cache)
        .map_err(|e| format!("lighting inspect {}: {e}", opts.replay()))
}

pub(super) fn inspect(args: &[String]) -> Result<String, String> {
    let opts = Options::parse(Command::Inspect, args)?;
    let gpu = Gpu::new(false)?;
    let inputs = Inputs::build(&opts);
    let baseline = counters(&gpu, &inputs, &opts)?;
    let s = baseline
        .totals(opts.word_cache)
        .map_err(|e| format!("lighting inspect {}: {e}", opts.replay()))?;
    let mut report = inputs.report(&gpu, &opts) + &s.report();
    if opts.compare_words {
        report.push_str(&words::compare(&gpu, &opts, &inputs, &baseline, &s)?);
    }
    report.push_str(&path::report(&gpu, &inputs, &opts, &baseline)?);
    Ok(report)
}

fn picture(gpu: &Gpu, opts: &Options) -> Result<Vec<u8>, String> {
    if opts.look.lightmap() {
        let fixture = Fixture::new(opts.scene);
        let lightmap = lightmap::Lightmap::new(&fixture);
        let mesh = Mesh::build(&fixture, Some(&lightmap));
        let renderer = Renderer::lightmap(gpu, &fixture, &mesh, opts)?;
        renderer.submit(gpu);
        return renderer.pixels(gpu);
    }
    picture_from(gpu, &Inputs::build(opts), opts)
}

fn picture_from(gpu: &Gpu, inputs: &Inputs, opts: &Options) -> Result<Vec<u8>, String> {
    let heatmap = Heatmap::for_channel(CHANNELS[opts.channel]);
    let output = if heatmap.is_some() {
        Output::Work
    } else {
        Output::Color
    };
    let renderer = Renderer::new(gpu, inputs, opts, output)?;
    renderer.submit(gpu);
    match heatmap {
        Some(map) => Ok(map.pixels(&renderer.counters(gpu)?)),
        None => renderer.pixels(gpu),
    }
}

fn replay(opts: &Options) {
    let channel = opts.look.channels()[opts.channel];
    println!("lighting capture {} --channel {channel}", opts.replay());
    if let Some(map) = Heatmap::for_channel(channel) {
        println!(
            "local {channel}/pixel | black=no opaque sample, blue=0, orange>={}",
            map.ceiling
        );
    }
}

pub(crate) fn capture(args: &[String]) -> Result<(), String> {
    let opts = Options::parse(Command::Capture, args)?;
    let gpu = Gpu::new(false)?;
    let pixels = picture(&gpu, &opts)?;
    println!("lighting | {}", gpu.description);
    replay(&opts);
    let [width, height] = opts.size;
    let suffix = if opts.look == options::Look::Native {
        String::new()
    } else {
        format!("-{}", opts.look.name())
    };
    save_pixels(
        pixels,
        FrameOpts {
            width,
            height,
            output: opts.output,
        },
        format!(
            "captures/factory/lighting-{}{suffix}-{}.png",
            opts.scene,
            opts.look.channels()[opts.channel]
        ),
    )
}

fn check_local_modes(
    gpu: &Gpu,
    inputs: &Inputs,
    opts: &Options,
    full: &Stats,
) -> Result<(), String> {
    let mut variant = opts.clone();
    for mode in [LocalMode::OpaqueOnly, LocalMode::Unoccluded, LocalMode::Off] {
        variant.local = mode;
        let s = diagnose(gpu, inputs, &variant)?;
        let same_lamps = s.candidates == full.candidates && s.eligible == full.eligible;
        let ok = match mode {
            LocalMode::OpaqueOnly => {
                same_lamps
                    && s.traced == full.traced
                    && s.blocked == full.blocked
                    && s.local_reads == full.local_reads
                    && s.lengths == full.lengths
                    && s.local_filtered == 0
                    && s.local_lit > 0
            }
            LocalMode::Unoccluded => same_lamps && s.traced == 0 && s.local_lit > 0,
            LocalMode::Off => s.candidates == 0 && s.local_lit == 0,
            LocalMode::Full => unreachable!(),
        };
        let same_sun = s.sun_traced == full.sun_traced
            && s.sun_reads == full.sun_reads
            && s.sun_filtered == full.sun_filtered
            && s.shadowed == full.shadowed
            && s.direct_lit == full.direct_lit;
        if !ok || !same_sun || s.visible != full.visible {
            return Err(format!(
                "lighting inspect {}: full={full:?} actual={s:?}",
                variant.replay()
            ));
        }
    }
    println!("frame {} | 4 local modes OK", opts.scene);
    Ok(())
}

pub(super) fn check() -> Result<(), String> {
    use super::layout::{Layout, LocalLayout};
    let gpu = Gpu::new(false)?;
    reference::check(&gpu)?;
    mountain::check(&gpu)?;
    for scene in LOCAL_SCENES {
        let mut opts = Options::preset(scene);
        // Odd width exercises padded readback for both color and counter textures.
        opts.size = [161, 90];
        let inputs = Inputs::build(&opts);
        let baseline = counters(&gpu, &inputs, &opts)?;
        let s = baseline.totals(opts.word_cache)?;
        let ok = match scene {
            "courtyard" => inputs.volumes.lamps == 64 && s.traced == 0 && s.eligible > 0,
            "walls" => {
                inputs.volumes.lamps == 64
                    && s.traced > s.visible
                    && s.blocked > 0
                    && s.local_filtered > 0
                    && s.blocked + s.local_filtered < s.traced
            }
            "atrium" => s.direct_lit > 0 && s.shadowed > 0 && s.sun_filtered > 0 && s.sun_reads > 0,
            "cave" => s.blocked > 0 && s.local_reads > 0,
            _ => unreachable!(),
        };
        if !ok || s.local_lit == 0 {
            return Err(format!("lighting inspect {}: {s:?}", opts.replay()));
        }
        println!(
            "frame {scene} | visible={} local_dda={} sun_dda={} OK",
            s.visible, s.traced, s.sun_traced
        );
        let audit = audit::check(&gpu, &opts, &s)?;
        check_visibility(&gpu, &inputs, &opts, &s, &audit)?;
        path::check(&gpu, &opts, &baseline)?;
        print!("{}", words::compare(&gpu, &opts, &inputs, &baseline, &s)?);
        if matches!(scene, "walls" | "atrium") {
            check_local_modes(&gpu, &inputs, &opts, &s)?;
        }
        if scene == "atrium" {
            let reference = picture(&gpu, &opts)?;
            for (local, sun) in [
                (Layout::Brick, Layout::Morton),
                (Layout::Morton, Layout::Brick),
            ] {
                opts.local_layout = LocalLayout::Column(local);
                opts.sun_layout = sun;
                let actual = picture(&gpu, &opts)?;
                words::compare_pixels(&opts, &reference, &actual)?;
            }
            println!("frame atrium | 3 local/sun layout pairs identical (RGBA8)");
        }
    }
    Ok(())
}

fn check_visibility(
    gpu: &Gpu,
    inputs: &Inputs,
    opts: &Options,
    baseline: &Stats,
    audit: &audit::Audit,
) -> Result<(), String> {
    let cached = Options {
        visibility_cache: true,
        ..opts.clone()
    };
    let data = Inputs::build(&cached);
    let actual = diagnose(gpu, &data, &cached)?;
    if (actual.candidates, actual.eligible, actual.local_filtered)
        != (
            baseline.candidates,
            baseline.eligible,
            baseline.local_filtered,
        )
        // All fixture lamps fit in the cache. The independent GPU box audit checks every ray.
        || actual.traced != audit.fallback
        || actual.blocked + audit.blocked != baseline.blocked
        || actual.local_reads + audit.potential_reads != baseline.local_reads
    {
        return Err(format!(
            "lighting inspect {}: baseline={baseline:?} audit={audit:?} cached={actual:?}",
            cached.replay()
        ));
    }
    for channel in [0, 3] {
        let reference = Options {
            channel,
            ..opts.clone()
        };
        let variant = Options {
            channel,
            ..cached.clone()
        };
        words::compare_pixels(
            &variant,
            &picture_from(gpu, inputs, &reference)?,
            &picture_from(gpu, &data, &variant)?,
        )?;
    }
    println!(
        "frame {} | static visibility dda={} -> {} | local and final RGBA8 identical",
        opts.scene, baseline.traced, actual.traced
    );
    Ok(())
}

#[cfg(test)]
mod tests;
