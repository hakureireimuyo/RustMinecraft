use super::Hud;
use crate::metrics::{TrendPoint, Trends};

type Series = (&'static str, fn(&TrendPoint) -> Option<f32>, [f32; 4]);
const SERIES: [Series; 4] = [
    ("FPS", |p| Some(p.fps), [0.4, 1.0, 0.6, 1.0]),
    ("GPU MS", |p| p.gpu_ms, [1.0, 0.72, 0.3, 1.0]),
    ("CHUNKS", |p| Some(p.chunks as f32), [0.4, 0.8, 1.0, 1.0]),
    ("TERRAIN MIB", |p| Some(p.memory_mb), [0.95, 0.65, 1.0, 1.0]),
];

impl Hud {
    pub(in crate::render) fn trends(&mut self, trends: &Trends, width: u32, height: u32) {
        let scale = 1.5_f32.min(width as f32 / 332.0).min(height as f32 / 216.0);
        let left = 10.0 * scale;
        let width = 312.0 * scale;
        self.rect(
            4.0 * scale,
            4.0 * scale,
            324.0 * scale,
            208.0 * scale,
            [0.02, 0.03, 0.05, 0.9],
        );
        self.text(
            left,
            9.0 * scale,
            scale,
            [1.0; 4],
            "PERFORMANCE   LAST 120 S   F6 CLOSE",
        );
        let Some(last) = trends.points.back() else {
            self.text(
                left,
                28.0 * scale,
                scale,
                [1.0; 4],
                "WAITING FOR FIRST SAMPLE",
            );
            return;
        };
        for (i, (name, value, color)) in SERIES.iter().enumerate() {
            let top = (24 + 46 * i) as f32 * scale;
            let maximum = trends.points.iter().filter_map(value).reduce(f32::max);
            let peak = maximum.unwrap_or(0.0);
            let max_label = maximum.map_or_else(|| "N/A".into(), |v| format!("{v:.1}"));
            let current = value(last).map_or_else(|| "N/A".into(), |v| format!("{v:.1}"));
            self.text(
                left,
                top,
                scale,
                *color,
                &format!("{name} {current}   MAX {max_label}"),
            );
            let bottom = top + 40.0 * scale;
            self.rect(left, bottom, width, scale, [0.32, 0.35, 0.38, 1.0]);
            let mut prev = None;
            for p in &trends.points {
                let Some(v) = value(p) else {
                    prev = None;
                    continue;
                };
                let age = (last.at - p.at).as_secs_f32();
                let x = left + width * (1.0 - age / Trends::SECONDS as f32);
                let y = bottom - 28.0 * scale * v / peak.max(0.01);
                if let Some((px, py, previous_age)) = prev
                    && previous_age - age < 2.0
                {
                    self.rect(px, py, x - px, scale, *color);
                    self.rect(x, y.min(py), scale, (y - py).abs() + scale, *color);
                } else {
                    self.rect(x, y, scale, scale, *color);
                }
                prev = Some((x, y, age));
            }
        }
    }
}
