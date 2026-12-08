//! Continuous world-space relief, shared by exact columns and all generation LODs.

use crate::world::noise::Perlin;

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) struct Relief {
    pub height: f32,
    pub caves_allowed: bool,
}

pub(super) fn sample(noise: &Perlin, persistence: f32, x: f32, z: f32) -> Relief {
    let region = noise.get(x / 450.0 + 21.3, z / 450.0 - 13.7);
    let plateau = smooth(-0.12, 0.26, region);
    let detail = noise.fbm(x / 110.0, z / 110.0, 3, 2.0, persistence);
    let base = 115.0 + 94.0 * plateau + 9.0 * detail;

    // A continuous crest connects the peaks; a separate envelope lowers it into saddles.
    let range = smooth(-0.12, 0.64, noise.get(x / 310.0 - 42.5, z / 310.0 + 31.2));
    let ridge = 1.0
        - smooth(
            0.0,
            0.63,
            noise.get(x / 200.0 + 4.8, z / 200.0 + 60.3).abs(),
        );
    let uncut = base + range * (26.0 + 132.0 * ridge + 15.0 * detail);

    // The same valley line opens into a broad lowland or cuts a narrow channel through a plateau.
    let valley_distance = noise.get(x / 480.0 - 9.7, z / 480.0 - 36.1).abs();
    // Spread deeper cuts over a longer slope so coarse samples still resolve both rims.
    let wall = smooth(
        0.035,
        0.46 - 0.16 * plateau + (uncut - base) / 400.0,
        valley_distance,
    );
    let floor = 76.0 + 50.0 * plateau + 4.0 * detail;
    let incision = 38.0 * plateau * (1.0 - smooth(0.015, 0.18, valley_distance));
    Relief {
        height: floor + wall * (uncut - floor) - incision,
        // Only plateau interiors and incised valley floors, never the mountain belt or open plains.
        caves_allowed: range < 0.1 && (plateau > 0.85 || wall < 0.22),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landscape_contains_flat_uplands_lowlands_peaks_and_cut_valleys() {
        let noise = Perlin::new(42);
        let h = |x, z| sample(&noise, 0.5, x, z).height;
        let mut found = [false; 5];
        for z in (-1024..1024).step_by(8) {
            for x in (-1024..1024).step_by(8) {
                let (x, z) = (x as f32, z as f32);
                let y = h(x, z);
                let flat = [(16., 0.), (-16., 0.), (0., 16.), (0., -16.)]
                    .iter()
                    .all(|&(dx, dz)| (h(x + dx, z + dz) - y).abs() < 4.0);
                found[0] |= flat && (108.0..125.0).contains(&y);
                found[1] |= flat && (200.0..220.0).contains(&y);
                found[2] |= y > 300.0 && h(x - 64.0, z).max(h(x + 64.0, z)) < y - 25.0;
                for (dx, dz) in [(1., 0.), (0., 1.)] {
                    let rim = |r: f32| h(x + dx * r, z + dz * r).min(h(x - dx * r, z - dz * r)) - y;
                    found[3] |= y < 95.0 && flat && rim(96.) > 16.0;
                    found[4] |= rim(40.) > 48.0;
                }
            }
        }
        assert_eq!(found, [true; 5]);
    }
}
