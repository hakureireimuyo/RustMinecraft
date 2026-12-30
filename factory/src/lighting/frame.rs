//! The frame workstation owns everything after the input snapshot, including GPU passes.

use super::core::{daylight, shadow};
mod fixtures;
mod mesh;
mod options;
mod post;
mod render;
mod renderer;
mod timing;
mod view;
mod volumes;

use std::time::Instant;

use super::gpu::Gpu;
use crate::pipeline::{FrameOpts, save_pixels};
use fixtures::Fixture;
pub(crate) use fixtures::SCENES;
use mesh::Mesh;
pub(crate) use options::CHANNELS;
use options::{Command, Options};
use renderer::Renderer;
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
        let volumes = Volumes::build(&fixture, opts.local_layout, opts.sun_layout);
        let cpu_ms =
            [built - start, meshed - built, meshed.elapsed()].map(|d| d.as_secs_f64() * 1e3);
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
        format!(
            "lighting | {}\n{}\nblocks={} triangles={} lamps={} glass={} max_lights/section={} dropped_refs={}\nCPU build once (ms) | fixture={fixture:.2} mesh={mesh:.2} volumes+bins={volumes:.2}\n",
            gpu.description,
            opts.replay(),
            self.fixture.blocks.len(),
            self.mesh.vertices.len() / 3,
            v.lamps,
            v.glass,
            v.max_span,
            v.dropped
        )
    }
}

#[derive(Debug, Default, PartialEq)]
struct Stats {
    visible: u64,
    local_lit: u64,
    filtered: u64,
    shadowed: u64,
    direct_lit: u64,
    candidates: u64,
    eligible: u64,
    traced: u64,
    local_reads: u64,
    blocked: u64,
    sun_traced: u64,
    sun_reads: u64,
}

fn diagnose(gpu: &Gpu, inputs: &Inputs, opts: &Options) -> Result<Stats, String> {
    let renderer = Renderer::new(gpu, inputs, opts, true)?;
    renderer.submit(gpu);
    let [local, other] = renderer.counters(gpu)?;
    let mut s = Stats::default();
    for (a, b) in local.into_iter().zip(other) {
        let [candidates, eligible, traced, reads] = a.map(u64::from);
        let [blocked, sun_traced, sun_reads, flags] = b.map(u64::from);
        if flags & 1 == 0 {
            continue;
        }
        s.visible += 1;
        s.local_lit += (flags >> 1) & 1;
        s.filtered += (flags >> 2) & 1;
        s.shadowed += (flags >> 3) & 1;
        s.direct_lit += (flags >> 4) & 1;
        s.candidates += candidates;
        s.eligible += eligible;
        s.traced += traced;
        s.local_reads += reads;
        s.blocked += blocked;
        s.sun_traced += sun_traced;
        s.sun_reads += sun_reads;
    }
    Ok(s)
}

pub(super) fn inspect(args: &[String]) -> Result<String, String> {
    let opts = Options::parse(Command::Inspect, args)?;
    let gpu = Gpu::new(false)?;
    let inputs = Inputs::build(&opts);
    let s = diagnose(&gpu, &inputs, &opts)?;
    Ok(format!(
        "{}visible opaque samples={} | local_lit={} direct_lit={} shadowed={} filtered={}\nlocal | candidates={} eligible={} dda={} blocked={} voxel_reads={}\nsun glass | dda={} voxel_reads={}\n",
        inputs.report(&gpu, &opts),
        s.visible,
        s.local_lit,
        s.direct_lit,
        s.shadowed,
        s.filtered,
        s.candidates,
        s.eligible,
        s.traced,
        s.blocked,
        s.local_reads,
        s.sun_traced,
        s.sun_reads
    ))
}

fn picture(gpu: &Gpu, opts: &Options) -> Result<Vec<u8>, String> {
    let inputs = Inputs::build(opts);
    let renderer = Renderer::new(gpu, &inputs, opts, false)?;
    renderer.submit(gpu);
    renderer.pixels(gpu)
}

pub(crate) fn capture(args: &[String]) -> Result<(), String> {
    let opts = Options::parse(Command::Capture, args)?;
    let gpu = Gpu::new(false)?;
    let pixels = picture(&gpu, &opts)?;
    println!(
        "lighting | {}\n{} --channel {}",
        gpu.description,
        opts.replay(),
        CHANNELS[opts.channel]
    );
    let [width, height] = opts.size;
    save_pixels(
        pixels,
        FrameOpts {
            width,
            height,
            output: opts.output,
        },
        format!("lighting-{}-{}", opts.scene, CHANNELS[opts.channel]),
    )
}

pub(super) fn check() -> Result<(), String> {
    use super::layout::Layout;
    let gpu = Gpu::new(false)?;
    for scene in SCENES {
        let mut opts = Options::preset(scene);
        // Odd width exercises padded readback for both color and counter textures.
        opts.size = [161, 90];
        let inputs = Inputs::build(&opts);
        let s = diagnose(&gpu, &inputs, &opts)?;
        let ok = match scene {
            "courtyard" => inputs.volumes.lamps == 64 && s.traced == 0 && s.eligible > 0,
            "walls" => inputs.volumes.lamps == 64 && s.traced > s.visible && s.blocked > 0,
            "atrium" => s.direct_lit > 0 && s.shadowed > 0 && s.filtered > 0 && s.sun_reads > 0,
            "cave" => s.blocked > 0 && s.local_reads > 0,
            _ => unreachable!(),
        };
        if !ok
            || s.local_lit == 0
            || s.blocked > s.traced
            || s.traced > s.eligible
            || s.eligible > s.candidates
        {
            return Err(format!("inspect lighting {}: {s:?}", opts.replay()));
        }
        println!(
            "frame {scene} | visible={} local_dda={} sun_dda={} OK",
            s.visible, s.traced, s.sun_traced
        );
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
                        "capture lighting {}: pixel=({}, {}) byte={} expected={} actual={}",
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
