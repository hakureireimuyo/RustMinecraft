//! CPU experiment for coplanar, opaque LOD surfaces. No atlas or GPU allocation.
use super::*;
use crate::world::block;

fn greedy_rectangles(tile: &RgbaImage) -> usize {
    let w = tile.width() as usize;
    let mut pixels: Vec<_> = tile.pixels().copied().map(Some).collect();
    let mut count = 0;
    for i in 0..pixels.len() {
        let Some(color) = pixels[i] else { continue };
        let width = pixels[i..i + w - i % w]
            .iter()
            .take_while(|p| **p == Some(color))
            .count();
        for row in pixels[i..].chunks_mut(w) {
            if row.len() < width || row[..width].iter().any(|p| *p != Some(color)) {
                break;
            }
            row[..width].fill(None);
        }
        count += 1;
    }
    count
}

// Compare with a single linear-light box filter over the original footprint.
fn error(source: &RgbaImage, mip: &RgbaImage, average: Rgba<u8>) -> (u8, u8) {
    let step = source.width() / mip.width();
    let mut peak = 0;
    let mut single_peak = 0;
    for (x, y, pixel) in mip.enumerate_pixels() {
        let mut sum = [0.0; 3];
        for dy in 0..step {
            for dx in 0..step {
                let p = source.get_pixel(x * step + dx, y * step + dy);
                for c in 0..3 {
                    sum[c] += f64::from(srgb_to_linear(p[c]));
                }
            }
        }
        for c in 0..3 {
            let mean = linear_to_srgb((sum[c] / f64::from(step * step)) as f32);
            peak = peak.max(mean.abs_diff(pixel[c]));
            single_peak = single_peak.max(mean.abs_diff(average[c]));
        }
    }
    (peak, single_peak)
}

#[test]
fn compare_lod_surface_materials() {
    let cases: [(&str, fn(u32, u32) -> bool); 5] = [
        ("solid", |_, _| false),
        ("split", |x, _| x >= 32),
        ("checker", |x, y| (x + y) % 2 == 0),
        ("trim", |x, y| x % 13 == 0 || y % 11 == 0),
        ("mosaic", |x, y| (x * 37 + y * 19 + x * y * 7) % 101 < 38),
    ];
    for (name, pattern) in cases {
        let source = RgbaImage::from_fn(64, 64, |x, y| {
            let id = if pattern(x, y) {
                block::SNOW
            } else {
                block::BASALT
            };
            let [r, g, b] = block::info(id).color;
            Rgba([r, g, b, 255])
        });
        let exact = greedy_rectangles(&source);
        let chain = generate(&source);
        let average = *chain.last().unwrap().get_pixel(0, 0);
        // Same 12-byte vertices and u32 indices for each independent quad.
        let quad = 4 * 12 + 6 * 4;
        let mut baked: Option<RgbaImage> = None;
        for mip in &chain[1..=4] {
            let rects = greedy_rectangles(mip);
            let (peak, single_peak) = error(&source, mip, average);
            let constant = mip.pixels().all(|p| p == mip.get_pixel(0, 0));
            let baked_bytes = quad + if constant { 4 } else { mip.as_raw().len() };
            let keep_ids = baked.is_none() && exact * quad <= baked_bytes;
            let bytes = if keep_ids {
                exact * quad
            } else {
                // Before switching, the exact face IDs still describe the full surface.
                let next = match &baked {
                    None => mip.clone(),
                    Some(prev) if prev.width() == 1 => prev.clone(),
                    Some(prev) => downsample_half(prev, Kind::Color),
                };
                if constant {
                    assert!(next.pixels().all(|p| p == mip.get_pixel(0, 0)));
                    baked = Some(solid(1, 1, next.get_pixel(0, 0).0));
                } else {
                    assert_eq!(&next, mip);
                    baked = Some(next);
                }
                baked_bytes
            };
            println!(
                "{name} side={} exact_tri={} filtered_tri={} rgba={} hybrid_bytes={} keep_ids={keep_ids} peak={} average_peak={}",
                mip.width(),
                2 * exact,
                2 * rects,
                mip.as_raw().len(),
                bytes,
                peak,
                single_peak
            );
            assert!(peak <= 1);
            assert_eq!(constant, rects == 1);
            match name {
                "solid" => assert_eq!(exact, 1),
                "split" => {
                    assert_eq!((exact, rects), (2, 2));
                    assert!(single_peak > 100);
                    assert_eq!(keep_ids, mip.width() > 4);
                }
                "checker" => assert_eq!((exact, rects), (4096, 1)),
                "trim" => {
                    assert!(!constant);
                    if mip.width() == 32 {
                        assert!(rects > exact);
                    }
                }
                _ => (),
            }
        }
    }
}
