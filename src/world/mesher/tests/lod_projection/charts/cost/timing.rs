//! Standalone optimized timing of the ID scan, excluding partitioning and encoding.
mod predict;
use predict::Estimate;
use std::{hint::black_box, time::Instant};

fn main() {
    let patterns: [(&str, [u16; 64]); 4] = [
        ("solid", [1; 64]),
        ("split", std::array::from_fn(|i| u16::from(i % 8 >= 4))),
        ("checker", std::array::from_fn(|i| ((i + i / 8) % 2) as u16)),
        (
            "mosaic",
            std::array::from_fn(|i| {
                let (x, y) = (i % 8, i / 8);
                u16::from((x * 37 + y * 19 + x * y * 7) % 101 < 38)
            }),
        ),
    ];
    for (name, ids) in patterns {
        let mut times = [0.; 11];
        for sample in &mut times {
            let start = Instant::now();
            for _ in 0..20000 {
                let mut estimate = Estimate::default();
                estimate.add(black_box(&ids), 8);
                black_box(estimate.choose(black_box(0)));
            }
            *sample = start.elapsed().as_secs_f64() * 1e9 / 20000.;
        }
        times.sort_by(f64::total_cmp);
        println!("{name} median_ns={:.1}", times[5]);
    }
}
