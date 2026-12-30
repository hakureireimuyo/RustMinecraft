//! Compare predictions with the original DDA. No predicted value feeds back into shading.
use std::time::{Duration, Instant};

use super::super::core::{bins, occupancy};
use super::{Gpu, Inputs, Options, Stats, diagnose};

pub(super) struct Summary {
    pub tiles: Vec<occupancy::Tile>,
    pub build_time: Duration,
}

impl Summary {
    pub fn build(masks: &[([usize; 3], u32)]) -> Self {
        let start = Instant::now();
        let tiles = occupancy::pack(masks);
        Self {
            tiles,
            build_time: start.elapsed(),
        }
    }

    pub fn report(&self) -> String {
        format!(
            "precheck audit | tile={}^3 payload={} B tile_size={} B CPU build once={:.3} ms\n",
            occupancy::EDGE,
            size_of_val(self.tiles.as_slice()),
            size_of::<occupancy::Tile>(),
            self.build_time.as_secs_f64() * 1e3
        )
    }
}

// A segment spanning 16 cells per axis can overlap five tiles, including partial endpoints.
const MAX_TILES: u64 = (1 + 16 / occupancy::EDGE as u64).pow(3);
const _: () = assert!(MAX_TILES * bins::LIMIT as u64 <= u16::MAX as u64);

#[derive(Debug, Default, PartialEq)]
pub(super) struct Audit {
    pub clear: u64,
    pub blocked: u64,
    pub fallback: u64,
    pub potential_reads: u64,
    pub tile_reads: u64,
    errors: u64,
    first_error: Option<usize>,
}

impl Audit {
    pub fn record(
        &mut self,
        pixel: usize,
        data: [u16; 4],
        traced: u64,
        reads: u64,
    ) -> Result<(), String> {
        let [decisions, other, saved, tiles] = data.map(u64::from);
        let (clear, blocked) = (decisions & 255, decisions >> 8);
        let (fallback, errors) = (other & 255, other >> 8);
        if clear + blocked + fallback != traced
            || errors > clear + blocked
            || saved > reads
            || (clear + blocked == 0 && saved > 0)
            || tiles > MAX_TILES * traced
        {
            return Err(format!(
                "预判计数不一致：pixel={pixel} dda={traced} reads={reads} audit={data:?}"
            ));
        }
        if errors > 0 {
            self.first_error.get_or_insert(pixel);
        }
        self.clear += clear;
        self.blocked += blocked;
        self.fallback += fallback;
        self.errors += errors;
        self.potential_reads += saved;
        self.tile_reads += tiles;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(pixel) = self.first_error {
            return Err(format!(
                "三维遮挡预判与原始 DDA 不一致：mismatches={} first_pixel={pixel}，不可启用跳过",
                self.errors
            ));
        }
        Ok(())
    }

    pub fn report(&self, traced: u64, reads: u64) -> String {
        let percent = |n: u64, total: u64| {
            if total == 0 {
                "n/a".to_owned()
            } else {
                format!("{:.2}%", 100. * n as f64 / total as f64)
            }
        };
        format!(
            "precheck vs dda | clear={} ({}) blocked={} ({}) fallback={} ({}) mismatches={}\n\
             precheck work | potential_voxel_reads_saved={} ({}) tile_reads={} | no rays skipped\n",
            self.clear,
            percent(self.clear, traced),
            self.blocked,
            percent(self.blocked, traced),
            self.fallback,
            percent(self.fallback, traced),
            self.errors,
            self.potential_reads,
            percent(self.potential_reads, reads),
            self.tile_reads
        )
    }
}

pub(super) fn check(gpu: &Gpu, opts: &Options, baseline: &Stats) -> Result<Audit, String> {
    let opts = Options {
        analysis: super::Analysis::Audit,
        ..opts.clone()
    };
    let inputs = Inputs::build(&opts);
    let mut observed = diagnose(gpu, &inputs, &opts)?;
    let audit = observed.audit.take().ok_or("没有读回预判计数")?;
    let exercised = match opts.scene {
        "courtyard" => audit == Audit::default(),
        "atrium" => audit.clear > 0 && audit.blocked > 0 && audit.fallback > 0,
        _ => audit.blocked > 0 && audit.fallback > 0,
    };
    if observed != *baseline || !exercised {
        return Err(format!(
            "lighting inspect {}: baseline={baseline:?} observed={observed:?} audit={audit:?}",
            opts.replay()
        ));
    }
    println!(
        "frame {} | precheck clear={} blocked={} fallback={} mismatches=0 | DDA unchanged",
        opts.scene, audit.clear, audit.blocked, audit.fallback
    );
    Ok(audit)
}

#[cfg(test)]
mod tests;
