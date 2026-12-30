//! The frame workstation owns everything after the input snapshot, including GPU passes.

use super::core::{daylight, shadow};
mod audit;
mod fixtures;
mod mesh;
mod metrics;
mod options;
mod path;
mod post;
mod render;
mod renderer;
mod timing;
mod view;
mod volumes;

use std::time::Instant;

use super::gpu::Gpu;
use fixtures::Fixture;
pub(crate) use fixtures::SCENES;
use mc_view::{FrameOpts, save_pixels};
use mesh::Mesh;
use metrics::{Heatmap, Stats};
pub(crate) use options::CHANNELS;
use options::{Analysis, Command, LocalMode, Options};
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
        let mesh = Mesh::build(&fixture);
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
            "lighting | {}\n{}\nblocks={} triangles={} lamps={} glass={} max_lights/section={} dropped_refs={}\nCPU build once (ms) | fixture={fixture:.2} mesh={mesh:.2} volumes+bins={volumes:.2}\n",
            gpu.description,
            opts.replay(),
            self.fixture.blocks.len(),
            self.mesh.vertices.len() / 3,
            v.lamps,
            v.glass,
            v.max_span,
            v.dropped
        );
        if let Some(summary) = &v.summary {
            report.push_str(&summary.report());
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
        .totals()
        .map_err(|e| format!("lighting inspect {}: {e}", opts.replay()))
}

pub(super) fn inspect(args: &[String]) -> Result<String, String> {
    let opts = Options::parse(Command::Inspect, args)?;
    let gpu = Gpu::new(false)?;
    let inputs = Inputs::build(&opts);
    let baseline = counters(&gpu, &inputs, &opts)?;
    let s = baseline
        .totals()
        .map_err(|e| format!("lighting inspect {}: {e}", opts.replay()))?;
    let mut report = inputs.report(&gpu, &opts) + &s.report();
    report.push_str(&path::report(&gpu, &inputs, &opts, &baseline)?);
    Ok(report)
}

fn picture(gpu: &Gpu, opts: &Options) -> Result<Vec<u8>, String> {
    let inputs = Inputs::build(opts);
    let heatmap = Heatmap::for_channel(CHANNELS[opts.channel]);
    let output = if heatmap.is_some() {
        Output::Work
    } else {
        Output::Color
    };
    let renderer = Renderer::new(gpu, &inputs, opts, output)?;
    renderer.submit(gpu);
    match heatmap {
        Some(map) => Ok(map.pixels(&renderer.counters(gpu)?)),
        None => renderer.pixels(gpu),
    }
}

fn replay(opts: &Options) {
    let channel = CHANNELS[opts.channel];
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
    save_pixels(
        pixels,
        FrameOpts {
            width,
            height,
            output: opts.output,
        },
        format!(
            "captures/factory/lighting-{}-{}.png",
            opts.scene, CHANNELS[opts.channel]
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
    use super::layout::Layout;
    let gpu = Gpu::new(false)?;
    for scene in SCENES {
        let mut opts = Options::preset(scene);
        // Odd width exercises padded readback for both color and counter textures.
        opts.size = [161, 90];
        let inputs = Inputs::build(&opts);
        let baseline = counters(&gpu, &inputs, &opts)?;
        let s = baseline.totals()?;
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
        audit::check(&gpu, &opts, &s)?;
        path::check(&gpu, &opts, &baseline)?;
        if matches!(scene, "walls" | "atrium") {
            check_local_modes(&gpu, &inputs, &opts, &s)?;
        }
        if scene == "atrium" {
            opts.local_layout = Layout::Linear;
            opts.sun_layout = Layout::Linear;
            let reference = picture(&gpu, &opts)?;
            for (local, sun) in [
                (Layout::Brick, Layout::Morton),
                (Layout::Morton, Layout::Brick),
            ] {
                opts.local_layout = local;
                opts.sun_layout = sun;
                let actual = picture(&gpu, &opts)?;
                if let Some(byte) = actual.iter().zip(&reference).position(|(a, b)| a != b) {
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
            }
            println!("frame atrium | 3 local/sun layout pairs identical (RGBA8)");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
