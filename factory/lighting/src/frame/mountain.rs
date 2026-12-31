//! Fixed receivers distinguish missing casters from a change of camera pixels.
mod panel;
mod probe;
mod proxy;
mod ridge;

use crate::gpu::Gpu;
use lighting_core::shadow;
use lod_core::tile::{TileKey, far_zfar_blocks};
use probe::{Casters, Probe, SIDE, Sample};
use ridge::{EYE, FLOOR, PLAIN, RIDGE, Tile, VIEW_RADIUS};
use std::f32::consts::FRAC_PI_2;
use terrain::units::MAX_WORLD_HEIGHT;
use visibility_core::Camera;

const CENTER: usize = SIDE / 2 * SIDE + SIDE / 2;

pub(crate) fn command(cmd: &str, args: &[String]) -> Result<(), String> {
    let mut output = None;
    let mut compare = false;
    for pair in args.chunks(2) {
        match pair {
            [flag, mode] if flag == "--compare" && mode == "proxy" && !compare => compare = true,
            [flag, path] if cmd == "capture" && flag == "--output" && output.is_none()
                && !path.is_empty() && !path.starts_with("--") => output = Some(path.into()),
            _ => return Err("远山只接受一次 `--compare proxy`，截图还可指定 `--output 路径`。请运行 `lighting help` 查看用法".into()),
        }
    }
    let gpu = Gpu::new(false)?;
    let samples = experiment(&gpu)?;
    if compare {
        let comparison = proxy::experiment(&gpu, &samples, true)?;
        if cmd == "capture" {
            panel::proxy(&samples, &comparison, output)?;
        }
    } else if cmd == "capture" {
        panel::save(&samples, output)?;
    }
    Ok(())
}

struct Samples {
    missing: Sample,
    deferred: Sample,
    joined: Sample,
    partial: Sample,
    refined: Sample,
    away: Sample,
    back: Sample,
    fault: Sample,
    earlier: Sample,
    later: Sample,
    later_missing: Sample,
}

fn build(leaves: &[TileKey]) -> Vec<Tile> {
    leaves.iter().map(|&key| Tile::build(key, leaves)).collect()
}

fn observer() -> Camera {
    let mut camera = Camera::new(EYE, FRAC_PI_2, 0.);
    camera.zfar = far_zfar_blocks(VIEW_RADIUS, MAX_WORLD_HEIGHT);
    camera
}

fn experiment(gpu: &Gpu) -> Result<Samples, String> {
    let camera = observer();
    let mut reverse = camera.clone();
    reverse.yaw = -FRAC_PI_2;
    // A frozen one-degree sunset, aligned to a shadow update in the game.
    let time = (shadow::time_at_elevation(1., false) * 2.).floor() * 0.5;
    println!(
        "lighting mountain | {}\neye={EYE:?} floor={FLOOR} seam_x={} grid={SIDE}x{SIDE} receivers={}",
        gpu.description,
        PLAIN.origin()[0],
        SIDE * SIDE
    );

    let parent = ridge::select(&camera, 0);
    let partial = ridge::select(&camera, 3);
    let refined = ridge::select(&camera, 4);
    if parent != [RIDGE] || partial != parent || refined != RIDGE.children().unwrap() {
        return Err(format!(
            "远山选档与预期不符：0/4={parent:?} 3/4={partial:?} 4/4={refined:?}"
        ));
    }
    let probe = Probe::new(gpu)?;
    let forward = |tiles: &[Tile]| probe.measure(tiles, &camera, time, Casters::Sun);
    let mut loading = build(&parent);
    let missing = forward(&loading)?;
    let later_missing = probe.measure(&loading, &camera, 43_020., Casters::Sun)?;
    // The plain is resident, but the old ridge mesh still has its open edge.
    loading.push(Tile::build(PLAIN, &[RIDGE, PLAIN]));
    let deferred = forward(&loading)?;
    let joined_tiles = build(&[RIDGE, PLAIN]);
    let joined = forward(&joined_tiles)?;
    let away = probe.measure(&joined_tiles, &reverse, time, Casters::Sun)?;
    let back = forward(&joined_tiles)?;
    let fault = probe.measure(&joined_tiles, &reverse, time, Casters::CameraThenSun)?;
    let with_plain = |mut leaves: Vec<TileKey>| {
        leaves.push(PLAIN);
        forward(&build(&leaves))
    };
    // Two neighboring live sky ticks, both with the same fully joined geometry.
    let earlier = probe.measure(&joined_tiles, &camera, 42_960., Casters::Sun)?;
    let later = probe.measure(&joined_tiles, &camera, later_missing.time, Casters::Sun)?;
    let samples = Samples {
        missing,
        deferred,
        joined,
        away,
        back,
        fault,
        partial: with_plain(partial)?,
        refined: with_plain(refined)?,
        earlier,
        later,
        later_missing,
    };
    println!(
        "vs joined | shadow = visibility < 0.5 | lost / gained = threshold crossings | changed = unequal f32"
    );
    for (name, sample) in [
        ("missing", &samples.missing),
        ("deferred", &samples.deferred),
        ("joined", &samples.joined),
        ("3/4 parent", &samples.partial),
        ("4/4 children", &samples.refined),
        ("turn 180", &samples.away),
        ("turn back", &samples.back),
        ("fault: camera cull", &samples.fault),
    ] {
        sample.report(name, &samples.joined);
    }
    println!("live sky | joined vs previous tick, missing vs joined at the same tick");
    samples.earlier.report("previous", &samples.earlier);
    samples.later.report("next", &samples.earlier);
    samples.later_missing.report("next missing", &samples.later);
    Ok(samples)
}

impl Sample {
    fn elevation(&self) -> f32 {
        shadow::sun_direction(self.time).y.asin().to_degrees()
    }

    fn shadowed(&self) -> usize {
        self.visibility.iter().filter(|&&v| v < 0.5).count()
    }

    fn report(&self, name: &str, baseline: &Sample) {
        let mut lost = 0;
        let mut gained = 0;
        let mut changed = 0;
        let mut max_delta = 0f32;
        for (&v, &reference) in self.visibility.iter().zip(&baseline.visibility) {
            lost += usize::from(v >= 0.5 && reference < 0.5);
            gained += usize::from(v < 0.5 && reference >= 0.5);
            changed += usize::from(v != reference);
            max_delta = max_delta.max((v - reference).abs());
        }
        println!(
            "{name:18} time={:.1}s sun={:.4}deg camera={} draws={} wall={} shadow={} lost={lost} gained={gained} changed={changed} max_delta={max_delta:.6} center={:.3} triangles={} bytes={}",
            self.time,
            self.elevation(),
            self.camera_tiles,
            self.shadow_draws,
            self.seam_area,
            self.shadowed(),
            self.visibility[CENTER],
            self.triangles,
            self.vertex_bytes
        );
    }
}

pub(super) fn check(gpu: &Gpu) -> Result<(), String> {
    let s = experiment(gpu)?;
    // The center ray exits through the seam. Both shoulders exit inside the ridge tile.
    let shoulders = [CENTER - 96 * SIDE, CENTER + 96 * SIDE];
    if s.missing.seam_area != 0
        || s.deferred.seam_area != 0
        || s.joined.seam_area != 11_840
        || s.missing.visibility != s.deferred.visibility
        || s.missing.visibility[CENTER] < 0.5
        || s.joined.visibility[CENTER] >= 0.5
        || shoulders
            .iter()
            .any(|&i| s.missing.visibility[i] >= 0.5 || s.joined.visibility[i] >= 0.5)
    {
        return Err("远山接缝对照失败，请运行 `lighting capture mountain` 检查山脊与两翼".into());
    }
    if s.partial.visibility != s.joined.visibility || s.refined.visibility[CENTER] >= 0.5 {
        return Err("远山换档对照失败，请检查子瓦片就绪顺序和外缘侧壁".into());
    }
    if s.joined.camera_tiles != 2
        || s.away.camera_tiles != 0
        || s.back.camera_tiles != 2
        || s.joined.shadow_draws == 0
        || s.away.shadow_draws != s.joined.shadow_draws
        || s.back.shadow_draws != s.joined.shadow_draws
        || s.away.visibility != s.joined.visibility
        || s.back.visibility != s.joined.visibility
        || s.fault.shadow_draws != 0
        || s.fault.visibility.iter().any(|&v| v != 1.)
    {
        return Err("远山转身对照失败，请检查相机与太阳视锥及反例".into());
    }
    if s.earlier.visibility[CENTER] < 0.5
        || s.later.visibility[CENTER] >= 0.5
        || s.later_missing.visibility[CENTER] < 0.5
    {
        return Err("相邻分钟对照失败，请核对太阳高度角和中央山脊的投影".into());
    }
    println!("mountain | seam, LOD handoff, turn, fault injection and sky step OK");
    proxy::experiment(gpu, &s, false)?.check(&s)
}
