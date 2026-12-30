//! Estimate empty-space skipping from visits made by the unchanged local DDA.
use std::fmt::Write;
use std::time::{Duration, Instant};

use super::super::core::bins::{GRID, LIMIT, SIDE};
use super::metrics::{Counters, READ_RANGES};
use super::{Analysis, Gpu, Inputs, Options, Output, Renderer};

const SIDE_CELLS: usize = (GRID * SIDE) as usize;
const _: () = assert!(LIMIT < 128); // The high bits of two length buckets carry flags.
const BANDS: [&str; 3] = ["1-8", "9-16", "17+"];

pub(super) struct TileMap {
    pub edge: u32,
    pub bits: Vec<u32>,
    pub build_time: Duration,
}

impl TileMap {
    pub fn build(edge: u32, masks: &[([usize; 3], u32)]) -> Self {
        let start = Instant::now();
        let e = edge as usize;
        assert!(Analysis::EDGES.contains(&edge) && SIDE_CELLS.is_multiple_of(e));
        let n = SIDE_CELLS / e;
        let mut bits = vec![0; n.pow(3).div_ceil(32)];
        for &([x, y, z], mask) in masks {
            if mask != 0 {
                let key = (y / e * n + z / e) * n + x / e;
                bits[key / 32] |= 1 << (key % 32);
            }
        }
        Self {
            edge,
            bits,
            build_time: start.elapsed(),
        }
    }

    pub fn measure(
        &self,
        gpu: &Gpu,
        inputs: &Inputs,
        opts: &Options,
        baseline: &Counters,
    ) -> Result<Profile, String> {
        let renderer = Renderer::new(gpu, inputs, opts, Output::Path(self))?;
        renderer.submit(gpu);
        renderer
            .path_counters(gpu)?
            .compare(baseline, self.edge)
            .map_err(|e| format!("inspect lighting {}: edge={} {e}", opts.replay(), self.edge))
    }
}

pub(super) struct PathCounters {
    pub lengths: Vec<[u16; 4]>,
    pub bands: [Vec<[u16; 4]>; 3],
}

#[derive(Debug, Default, PartialEq)]
struct Band {
    rays: u64,
    reads: u64,
    queries: u64,
    empty: u64,
    saved: u64,
}

impl Band {
    fn add(&mut self, rays: u64, [reads, queries, empty, saved]: [u64; 4]) {
        self.rays += rays;
        self.reads += reads;
        self.queries += queries;
        self.empty += empty;
        self.saved += saved;
    }

    fn line(&self, label: &str) -> String {
        let ratio = |a: u64, b: u64, scale: f64, suffix: &str| {
            if b == 0 {
                "n/a".to_string()
            } else {
                format!("{:.2}{suffix}", scale * a as f64 / b as f64)
            }
        };
        // One u32 per tile query plus one per remaining fine read, not hardware traffic.
        let words = self.reads - self.saved + self.queries;
        let delta = if self.reads == 0 {
            "n/a".to_string()
        } else {
            format!("{:+.2}%", 100. * (words as f64 / self.reads as f64 - 1.))
        };
        format!(
            "  {label} | dda={} voxel_reads={} tile_queries={} empty_tiles={} potential_voxel_reads_saved={} ({}) queries/dda={} saved/query={} modeled_word_reads={words} ({delta})\n",
            self.rays,
            self.reads,
            self.queries,
            self.empty,
            self.saved,
            ratio(self.saved, self.reads, 100., "%"),
            ratio(self.queries, self.rays, 1., ""),
            ratio(self.saved, self.queries, 1., "")
        )
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Profile {
    total: Band,
    bands: [Band; 3],
    zero: u64,
}

impl PathCounters {
    fn compare(&self, baseline: &Counters, edge: u32) -> Result<Profile, String> {
        let mut profile = Profile::default();
        let len = baseline.local.len();
        if self.lengths.len() != len || self.bands.iter().any(|b| b.len() != len) {
            return Err("路径附件大小与基线不一致".into());
        }
        for (i, &packed) in self.lengths.iter().enumerate() {
            let mut lengths = packed;
            let visible = lengths[0] & 0x0080 != 0;
            if visible != (baseline.other[i][3] & 1 != 0) {
                return Err(format!("可见面与基线不一致：pixel={i}"));
            }
            if !visible {
                continue;
            }
            if lengths[0] & 0x8000 != 0 {
                return Err(format!("空区域内读到非空体素：pixel={i}"));
            }
            lengths[0] &= 0x7f7f;
            if lengths != baseline.lengths[i] {
                return Err(format!("DDA 长度分布改变：pixel={i}"));
            }
            let mut ranges = [[0u64; 3]; 3];
            let zero = u64::from(lengths[0] & 255);
            profile.zero += zero;
            profile.total.rays += zero;
            for (j, (min, max)) in READ_RANGES.into_iter().enumerate().skip(1) {
                let count = u64::from((lengths[j % 4] >> (8 * (j / 4))) & 255);
                let [rays, lo, hi] = &mut ranges[((j - 1) / 2).min(2)];
                *rays += count;
                *lo += min * count;
                *hi += max * count;
            }
            let mut pixel_reads = 0;
            for (j, [rays, lo, hi]) in ranges.into_iter().enumerate() {
                let data = self.bands[j][i].map(u64::from);
                let [reads, queries, empty, saved] = data;
                // A straight segment crosses at most 3*(edge-1) internal planes per tile.
                let max_run = u64::from(3 * edge - 2);
                let valid_runs =
                    |tiles: u64, cells: u64| (tiles..=tiles * max_run).contains(&cells);
                if !(lo..=hi).contains(&reads)
                    || !(rays..=reads).contains(&queries)
                    || empty > queries
                    || saved > reads
                    || !valid_runs(empty, saved)
                    || !valid_runs(queries - empty, reads - saved)
                {
                    return Err(format!(
                        "路径计数不一致：pixel={i} band={} rays={rays} counts={data:?}",
                        BANDS[j]
                    ));
                }
                pixel_reads += reads;
                profile.bands[j].add(rays, data);
                profile.total.add(rays, data);
            }
            if pixel_reads != u64::from(baseline.local[i][3]) {
                return Err(format!("读格数与基线不一致：pixel={i} reads={pixel_reads}"));
            }
        }
        Ok(profile)
    }
}

impl Profile {
    pub fn report(&self, map: &TileMap) -> String {
        let mut report = String::new();
        writeln!(report, "path tiles | tile={}^3 payload={} B CPU build once={:.3} ms | zero_reads={} | DDA counts match, no rays skipped",
            map.edge, size_of_val(map.bits.as_slice()), map.build_time.as_secs_f64()*1e3, self.zero).unwrap();
        report.push_str(&self.total.line("all"));
        for (label, band) in BANDS.into_iter().zip(&self.bands) {
            report.push_str(&band.line(label));
        }
        report
    }
}

pub(super) fn report(
    gpu: &Gpu,
    inputs: &Inputs,
    opts: &Options,
    baseline: &Counters,
) -> Result<String, String> {
    let mut report = String::new();
    let mut previous: Option<Profile> = None;
    for map in &inputs.volumes.path_tiles {
        let profile = map.measure(gpu, inputs, opts, baseline)?;
        if let Some(prev) = &previous {
            for (a, b) in prev.bands.iter().zip(&profile.bands) {
                if a.reads != b.reads
                    || a.queries < b.queries
                    || a.empty < b.empty
                    || a.saved < b.saved
                {
                    return Err(format!(
                        "区域合并后计数异常：{} edge={} {a:?} -> {b:?}",
                        opts.replay(),
                        map.edge
                    ));
                }
            }
        }
        report.push_str(&profile.report(map));
        previous = Some(profile);
    }
    Ok(report)
}

pub(super) fn check(gpu: &Gpu, opts: &Options, baseline: &Counters) -> Result<(), String> {
    let opts = Options {
        analysis: Analysis::Path(Analysis::EDGES),
        ..opts.clone()
    };
    let inputs = Inputs::build(&opts);
    report(gpu, &inputs, &opts, baseline)?;
    println!("frame {} | path tiles 2/4/8 OK | DDA unchanged", opts.scene);
    Ok(())
}

#[cfg(test)]
mod tests;
