//! CPU-only comparison of two projections of the same opaque material.
use super::*;
use glam::Vec3;
use std::collections::BTreeMap;

#[derive(Debug)]
pub(crate) struct Edge {
    pub block: u16,
    pub face: usize,
    pub delta: [[i64; 2]; 2],
}

// Endpoints lie on whole tile boundaries, so only the signed increments matter.
fn sample(tile: &RgbaImage, delta: [i64; 2], t: f64) -> Vec3 {
    let size = tile.width() as i64;
    let [x, y] = delta.map(|d| d as f64 * t * size as f64 - 0.5);
    let pixel = |u: i64, v: i64| {
        let [r, g, b, _] = tile
            .get_pixel(u.rem_euclid(size) as u32, v.rem_euclid(size) as u32)
            .0;
        Vec3::from_array([r, g, b].map(mipmap::srgb_to_linear))
    };
    // Difference form preserves identical texels exactly, including the final mip.
    let mix = |a: Vec3, b: Vec3, t: f64| a + (b - a) * t as f32;
    let row = |v| {
        mix(
            pixel(x.floor() as i64, v),
            pixel(x.floor() as i64 + 1, v),
            x - x.floor(),
        )
    };
    mix(
        row(y.floor() as i64),
        row(y.floor() as i64 + 1),
        y - y.floor(),
    )
}

#[derive(Default)]
struct Errors {
    samples: usize,
    seam: f64,
    constant: f64,
}
impl Errors {
    fn add(&mut self, tile: &RgbaImage, mean: Vec3, edge: &Edge) {
        let span = edge
            .delta
            .iter()
            .flatten()
            .map(|d| d.unsigned_abs())
            .max()
            .unwrap();
        let count = 2 * span * u64::from(tile.width()) + 1;
        for i in 0..count {
            let t = (i as f64 + 0.5) / count as f64;
            let [a, b] = edge.delta.map(|d| sample(tile, d, t));
            self.seam += (a - b).abs().element_sum() as f64 / 3.;
            self.constant += ((a - mean).abs() + (b - mean).abs()).element_sum() as f64 / 6.;
            self.samples += 1;
        }
    }
}

fn compare<'a>(label: &str, groups: impl Iterator<Item = (RgbaImage, Vec<&'a Edge>)>) {
    let mut rows = BTreeMap::<u32, Errors>::new();
    for (tile, edges) in groups {
        let chain = mipmap::generate(&tile);
        let mean = sample(chain.last().unwrap(), [0, 0], 0.);
        for mip in &chain {
            let row = rows.entry(mip.width()).or_default();
            for edge in &edges {
                row.add(mip, mean, edge);
            }
        }
    }
    for (side, row) in rows.into_iter().rev() {
        if side == 1 {
            assert_eq!((row.seam, row.constant), (0., 0.));
        }
        eprintln!(
            "{label} side={side} samples={} seam={:.6} constant={:.6}",
            row.samples,
            row.seam / row.samples as f64,
            row.constant / row.samples as f64
        );
    }
}

pub(crate) fn measure(lib: &MaterialLibrary, edges: &[Edge], label: &str) {
    let mut layers = BTreeMap::<u32, Vec<_>>::new();
    let mut fallback = 0;
    let mut skipped = 0;
    for edge in edges {
        let binding = lib.faces[usize::from(edge.block) * 6 + edge.face];
        if !crate::world::block::info(edge.block).is_opaque {
            skipped += 1;
        } else if binding.layer == 0 {
            fallback += 1;
        } else {
            layers.entry(binding.layer).or_default().push(edge);
        }
    }
    layers.retain(|&layer, group| {
        let opaque = lib.colors[layer as usize].pixels().all(|p| p[3] == 255);
        if !opaque {
            skipped += group.len();
        }
        opaque
    });
    eprintln!(
        "{label} edges={} textured={} fallback={fallback} skipped={skipped}",
        edges.len(),
        edges.len() - fallback - skipped
    );
    compare(
        &format!("{label} pack"),
        layers
            .into_iter()
            .map(|(layer, group)| (lib.colors[layer as usize].clone(), group)),
    );
    if edges.is_empty() {
        return;
    }
    for (name, width) in [("fine", 1), ("broad", 8)] {
        let tile = RgbaImage::from_fn(16, 16, |x, _| {
            let v = if x / width % 2 == 0 { 64 } else { 192 };
            image::Rgba([v, v, v, 255])
        });
        compare(
            &format!("{label} {name}"),
            std::iter::once((tile, edges.iter().collect())),
        );
    }
}

#[test]
fn repeat_and_linear_light_at_texel_boundaries() {
    let tile = RgbaImage::from_fn(2, 2, |x, _| image::Rgba([x as u8 * 255, 0, 0, 255]));
    assert_eq!(sample(&tile, [-1, 0], 0.25), Vec3::X);
    assert_eq!(sample(&tile, [1, 0], 0.25), Vec3::ZERO);
    assert_eq!(sample(&tile, [1, 0], 1.), Vec3::X * 0.5);
    let mut row = Errors::default();
    row.add(
        &tile,
        Vec3::X * 0.5,
        &Edge {
            block: 1,
            face: 0,
            delta: [[1, 0], [-1, 0]],
        },
    );
    assert!(row.seam > 0. && row.constant > 0.);
}
