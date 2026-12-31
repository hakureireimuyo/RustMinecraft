//! A tile owns its sun caster. Only changes to its own column data replace its buffer.
mod natural;
use super::{
    CENTER, Samples, observer,
    probe::{Casters, Probe, Resident, Sample},
    ridge::{self, PLAIN, Profile, RIDGE, Tile},
};
use crate::gpu::Gpu;
use lod_core::tile::TileKey;
use std::{collections::BTreeMap, hint::black_box, time::Instant};
use visibility_core::Camera;

#[derive(Default)]
struct CastersByTile {
    tiles: BTreeMap<TileKey, (Profile, Resident)>,
}

impl CastersByTile {
    // The fixture profile stands in for a revision of a tile's solid intervals.
    fn update(
        &mut self,
        probe: &Probe<'_>,
        leaves: &[(TileKey, Profile)],
        expected: &[TileKey],
    ) -> Result<(), String> {
        let mut rebuilt = Vec::new();
        let mut uploaded = 0;
        for &(key, profile) in leaves {
            if self
                .tiles
                .get(&key)
                .is_some_and(|(prev, _)| *prev == profile)
            {
                continue;
            }
            let tile = Tile::proxy(key, &profile.columns(key));
            let resident = probe.upload(&tile);
            uploaded += resident.bytes();
            rebuilt.push(key);
            self.tiles.insert(key, (profile, resident));
        }
        // Select the full replacement set before dropping the old parent.
        self.tiles
            .retain(|key, _| leaves.iter().any(|(k, _)| k == key));
        if rebuilt != expected || self.tiles.len() != leaves.len() {
            return Err(format!(
                "投影网格更新范围异常，期望 {expected:?}，实际 {rebuilt:?}，目标瓦片 {leaves:?}"
            ));
        }
        print!("rebuild={} upload={uploaded} B | ", rebuilt.len());
        Ok(())
    }

    fn measure(&self, probe: &Probe<'_>, camera: &Camera, time: f32) -> Result<Sample, String> {
        probe.measure_resident(
            self.tiles.values().map(|(_, tile)| tile),
            camera,
            time,
            Casters::Sun,
        )
    }
}

pub(super) struct Comparison {
    pub alone: Sample,
    joined: Sample,
    pub tunnel_reference: Sample,
    pub tunnel: Sample,
    pub envelope: Sample,
    pub refined: Sample,
    pub held: Sample,
}

fn build_cost(label: &str, key: TileKey, columns: &[impl AsRef<[(u16, u16)]>]) {
    let build = || Tile::proxy(key, black_box(columns));
    let mesh = build();
    let mut samples = [0.; 31];
    for value in &mut samples {
        let start = Instant::now();
        let tile = black_box(build());
        *value = start.elapsed().as_secs_f64() * 1e6;
        drop(tile);
    }
    let [p50, p95, _] = crate::rays::percentiles(&mut samples);
    println!(
        "proxy CPU {label} {key:?} | columns -> vertices (us, 31 samples) p50={p50:.2} p95={p95:.2} bytes={}",
        size_of_val(mesh.vertices.as_slice())
    );
}

pub(super) fn experiment(
    gpu: &Gpu,
    original: &Samples,
    measure_costs: bool,
) -> Result<Comparison, String> {
    use Profile::*;
    let camera = observer();
    let mut reverse = camera.clone();
    reverse.yaw = -camera.yaw;
    let probe = Probe::new(gpu)?;
    let time = original.joined.time;
    let mut cache = CastersByTile::default();
    let ridge = (RIDGE, Ridge);
    let plain = (PLAIN, Ridge);
    println!(
        "mountain proxy | resident position buffers | same-time joined L4 reference until LOD change"
    );
    cache.update(&probe, &[ridge], &[RIDGE])?;
    let alone = cache.measure(&probe, &camera, time)?;
    alone.report("proxy alone", &original.joined);

    cache.update(&probe, &[ridge, plain], &[PLAIN])?;
    let joined = cache.measure(&probe, &camera, time)?;
    joined.report("plain arrives", &original.joined);
    let away = cache.measure(&probe, &reverse, time)?;
    away.report("turn 180", &joined);
    if away.camera_tiles != 0
        || away.shadow_draws != joined.shadow_draws
        || away.visibility != joined.visibility
    {
        return Err("独立投影在原地转身时发生变化".into());
    }
    cache.update(&probe, &[ridge], &[])?;
    let unloaded = cache.measure(&probe, &camera, time)?;
    unloaded.report("plain leaves", &original.joined);
    if unloaded.visibility != alone.visibility {
        return Err("相邻平地卸载后，山体单独投影与首次加载不一致".into());
    }
    for baseline in [&original.earlier, &original.later] {
        let current = cache.measure(&probe, &camera, baseline.time)?;
        current.report("proxy sky tick", baseline);
        current.check_shadow("整分钟日照", baseline)?;
    }

    println!("tunnel | vs complete layered reference, envelope deliberately fills the opening");
    let both = [RIDGE, PLAIN];
    let reference = both.map(|key| Tile::reference(key, &both, Tunnel));
    let tunnel_reference = probe.measure(&reference, &camera, time, Casters::Sun)?;
    tunnel_reference.report("open passage", &tunnel_reference);
    cache.update(&probe, &[ridge, plain], &[PLAIN])?;
    let reloaded = cache.measure(&probe, &camera, time)?;
    reloaded.report("reload vs joined", &original.joined);
    if reloaded.visibility != joined.visibility {
        return Err("平地重新加载后，独立投影与首次拼接不一致".into());
    }
    cache.update(&probe, &[(RIDGE, Tunnel), plain], &[RIDGE])?;
    let tunnel = cache.measure(&probe, &camera, time)?;
    tunnel.report("layered proxy", &tunnel_reference);
    cache.update(&probe, &[(RIDGE, Envelope), plain], &[RIDGE])?;
    let envelope = cache.measure(&probe, &camera, time)?;
    envelope.report("height only", &tunnel_reference);

    cache.update(&probe, &[ridge, plain], &[RIDGE])?;
    let restored = cache.measure(&probe, &camera, time)?;
    restored.report("restore vs joined", &original.joined);
    if restored.visibility != joined.visibility {
        return Err("填回山洞后阴影与原始独立投影不一致".into());
    }

    println!("LOD | 3/4 vs joined L4, then hold L4 or replace with L3 vs complete L3 reference");
    let leaves = |ready| {
        let mut keys: Vec<_> = ridge::select(&camera, ready)
            .into_iter()
            .map(|key| (key, Ridge))
            .collect();
        keys.push(plain);
        keys
    };
    cache.update(&probe, &leaves(3), &[])?;
    let held = cache.measure(&probe, &camera, time)?;
    held.report("3/4 ready", &original.joined);
    held.report("hold vs L3", &original.refined);
    cache.update(&probe, &leaves(4), &RIDGE.children().unwrap())?;
    let refined = cache.measure(&probe, &camera, time)?;
    refined.report("swap vs L3", &original.refined);

    if measure_costs {
        build_cost("ridge", RIDGE, &Ridge.columns(RIDGE));
        build_cost("plain", PLAIN, &Ridge.columns(PLAIN));
        build_cost("tunnel", RIDGE, &Tunnel.columns(RIDGE));
    }
    natural::compare(&probe, &camera, time, measure_costs)?;
    Ok(Comparison {
        alone,
        joined,
        tunnel_reference,
        tunnel,
        envelope,
        held,
        refined,
    })
}

impl Sample {
    fn first_shadow_difference(&self, baseline: &Self) -> Option<usize> {
        self.visibility
            .iter()
            .zip(&baseline.visibility)
            .position(|(&a, &b)| (a < 0.5) != (b < 0.5))
    }

    fn check_shadow(&self, label: &str, baseline: &Self) -> Result<(), String> {
        if let Some(index) = self.first_shadow_difference(baseline) {
            return Err(format!(
                "独立投影 {label} 在 {} 秒第 {index} 格明暗与参照不同，可见度 {}，参照 {}",
                self.time, self.visibility[index], baseline.visibility[index]
            ));
        }
        Ok(())
    }
}

impl Comparison {
    pub(super) fn check(&self, original: &Samples) -> Result<(), String> {
        for (label, sample, baseline) in [
            ("山体独立加载", &self.alone, &original.joined),
            ("邻居就绪", &self.joined, &original.joined),
            ("父级保留", &self.held, &original.joined),
            ("四子接管", &self.refined, &original.refined),
            ("山洞开口", &self.tunnel, &self.tunnel_reference),
        ] {
            sample.check_shadow(label, baseline)?;
        }
        if self.tunnel.visibility[CENTER] < 0.5 || self.envelope.visibility[CENTER] >= 0.5 {
            return Err("山洞透光或高度包络误遮挡反例失败".into());
        }
        if self
            .held
            .first_shadow_difference(&original.refined)
            .is_none()
        {
            return Err("粗细档对照未检出任何影边变化".into());
        }
        println!(
            "mountain proxy | residency, sky ticks, LOD handoff, tunnel and natural tile boundaries OK"
        );
        Ok(())
    }
}
