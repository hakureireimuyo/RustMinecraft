//! Decode the depth-tested integer attachments from metrics.wgsl, never a timed frame.

use super::audit::Audit;
use crate::core::bins::{GRID, LIMIT, SIDE};
use mc_view::canvas::sequential_color;

// Each grid plane can be crossed at most once. Outcomes use bytes, total reads a u16.
const MAX_READS: usize = 3 * (GRID * SIDE) as usize;
const _: () = assert!(LIMIT <= u8::MAX as usize);
const _: () = assert!(LIMIT * MAX_READS <= u16::MAX as usize);
pub(super) const READ_RANGES: [(u64, u64); 8] = [
    (0, 0),
    (1, 4),
    (5, 8),
    (9, 12),
    (13, 16),
    (17, 20),
    (21, 24),
    (25, MAX_READS as u64),
];

pub(super) struct Counters {
    pub local: Vec<[u16; 4]>,
    pub other: Vec<[u16; 4]>,
    pub lengths: Vec<[u16; 4]>,
    pub audit: Option<Vec<[u16; 4]>>,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Stats {
    pub visible: u64,
    pub local_lit: u64,
    pub sun_filtered: u64,
    pub shadowed: u64,
    pub direct_lit: u64,
    pub candidates: u64,
    pub eligible: u64,
    pub traced: u64,
    pub local_reads: u64,
    pub word_reads: u64,
    pub blocked: u64,
    pub local_filtered: u64,
    pub lengths: [u64; 8],
    pub sun_traced: u64,
    pub sun_reads: u64,
    pub audit: Option<Audit>,
}

impl Counters {
    pub fn totals(&self, word_cache: bool) -> Result<Stats, String> {
        let mut s = Stats {
            audit: self.audit.as_ref().map(|_| Audit::default()),
            ..Stats::default()
        };
        for (i, pixel) in self.local.iter().enumerate() {
            let [outcomes, words, sun_reads, flags] = self.other[i].map(u64::from);
            if flags & 1 == 0 {
                continue;
            }
            let [candidates, eligible, traced, reads] = pixel.map(u64::from);
            let blocked = outcomes & 255;
            let filtered = outcomes >> 8;
            let bins = self.lengths[i];
            let mut rays = 0;
            let (mut min_reads, mut max_reads) = (0, 0);
            for (j, (lo, hi)) in READ_RANGES.into_iter().enumerate() {
                let count = u64::from((bins[j % 4] >> (8 * (j / 4))) & 255);
                s.lengths[j] += count;
                rays += count;
                min_reads += count * lo;
                max_reads += count * hi;
            }
            if rays != traced
                || !(min_reads..=max_reads).contains(&reads)
                || blocked + filtered > traced
                || traced > eligible
                || eligible > candidates
                || candidates > LIMIT as u64
            {
                return Err(format!(
                    "局部光计数不一致：pixel={i} candidates={candidates} eligible={eligible} dda={traced} blocked={blocked} filtered={filtered} histogram={rays} reads={reads} expected={min_reads}..{max_reads}"
                ));
            }
            // Every nonempty ray loads its own first word. No word holds more than eight cells.
            let nonempty = traced - u64::from(bins[0] & 255);
            if flags & 64 != 0
                || !(nonempty..=reads).contains(&words)
                || reads > 8 * words
                || (!word_cache && words != reads)
            {
                return Err(format!(
                    "局部光读字数不一致：pixel={i} nonempty={nonempty} voxel_reads={reads} word_reads={words} cache={word_cache}"
                ));
            }
            if let (Some(data), Some(audit)) = (&self.audit, &mut s.audit) {
                audit.record(i, data[i], traced, reads)?;
            }
            s.visible += 1;
            s.local_lit += (flags >> 1) & 1;
            s.sun_filtered += (flags >> 2) & 1;
            s.shadowed += (flags >> 3) & 1;
            s.direct_lit += (flags >> 4) & 1;
            s.candidates += candidates;
            s.eligible += eligible;
            s.traced += traced;
            s.local_reads += reads;
            s.word_reads += words;
            s.blocked += blocked;
            s.local_filtered += filtered;
            s.sun_traced += (flags >> 5) & 1;
            s.sun_reads += sun_reads;
        }
        if let Some(audit) = &s.audit {
            audit.validate()?;
        }
        Ok(s)
    }
}

impl Stats {
    pub fn words(&self) -> String {
        let reused = self.local_reads - self.word_reads;
        let ratio = if self.local_reads == 0 {
            "n/a".to_owned()
        } else {
            format!("{:.2}%", 100. * reused as f64 / self.local_reads as f64)
        };
        format!("word_reads={} reused={reused} ({ratio})", self.word_reads)
    }

    pub fn report(&self) -> String {
        let [zero, a, b, c, d, e, f, tail] = self.lengths;
        let mut report = format!(
            "visible opaque samples={} | local_lit={} direct_lit={} shadowed={} sun_filtered={}\n\
             local | candidates={} eligible={} dda={} bypassed={} voxel_reads={}\n\
             local masks | {} | logical u32 loads, not hardware counters\n\
             local dda | clear={} blocked={} filtered={}\n\
             local reads/dda | 0={zero} 1-4={a} 5-8={b} 9-12={c} 13-16={d} 17-20={e} 21-24={f} 25+={tail}\n\
             sun glass | dda={} voxel_reads={}\n",
            self.visible,
            self.local_lit,
            self.direct_lit,
            self.shadowed,
            self.sun_filtered,
            self.candidates,
            self.eligible,
            self.traced,
            self.eligible - self.traced,
            self.local_reads,
            self.words(),
            self.traced - self.blocked - self.local_filtered,
            self.blocked,
            self.local_filtered,
            self.sun_traced,
            self.sun_reads
        );
        if let Some(audit) = &self.audit {
            report.push_str(&audit.report(self.traced, self.local_reads));
        }
        report
    }
}

pub(super) struct Heatmap {
    lane: usize,
    pub ceiling: usize,
}

impl Heatmap {
    pub fn for_channel(name: &str) -> Option<Self> {
        let (lane, ceiling) = match name {
            "candidates" => (0, LIMIT),
            "dda" => (2, LIMIT),
            "voxel-reads" => (3, 512),
            _ => return None,
        };
        Some(Self { lane, ceiling })
    }

    pub fn pixels(&self, counters: &Counters) -> Vec<u8> {
        // A fixed scale keeps different scenes and modes comparable, including zero-work frames.
        let palette: Vec<_> = (0..=self.ceiling)
            .map(|n| sequential_color(n as f32 / self.ceiling as f32))
            .collect();
        let mut rgba = Vec::with_capacity(counters.local.len() * 4);
        for (sample, other) in counters.local.iter().zip(&counters.other) {
            let color = if other[3] & 1 == 0 {
                [0, 0, 0, 255]
            } else {
                palette[usize::from(sample[self.lane]).min(self.ceiling)]
            };
            rgba.extend_from_slice(&color);
        }
        rgba
    }
}

#[cfg(test)]
mod tests;
