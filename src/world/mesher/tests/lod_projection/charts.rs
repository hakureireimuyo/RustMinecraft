//! Axis-aligned charts only. Face and depth keep stacked surfaces independent.
use super::*;
use crate::world::binary::{Reader, Writer};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use image::{Rgba, RgbaImage};
use std::io::{Read, Write};

type Key = (u8, u16, u16, u16, u8);
type Charts = BTreeMap<Key, RgbaImage>;

fn charts(rays: &Rays) -> Charts {
    let mut planes = BTreeMap::new();
    for (&(face, u, v), hits) in rays {
        for (&depth, &id) in hits {
            planes
                .entry((face as u8, depth))
                .or_insert_with(BTreeMap::new)
                .insert((u, v), block::info(id).color);
        }
    }
    let mut out = Charts::new();
    for ((face, d), mut cells) in planes {
        while let Some((&(u, v), _)) = cells.first_key_value() {
            let n = [8, 4, 2, 1]
                .into_iter()
                .find(|&n| (0..n).all(|x| (0..n).all(|y| cells.contains_key(&(u + x, v + y)))))
                .unwrap();
            let image = RgbaImage::from_fn(n.into(), n.into(), |x, y| {
                let [r, g, b] = cells.remove(&(u + x as u16, v + y as u16)).unwrap();
                Rgba([r, g, b, 255])
            });
            out.insert((face, d, u, v, n as u8), image);
        }
    }
    out
}

fn roundtrip(input: &Charts, compact: bool) -> (Charts, usize, usize, usize) {
    let mut w = Writer::new(0);
    w.bytes(b"LCHT");
    w.u8(1);
    w.u32(input.len() as u32);
    let mut mixed = 0;
    for (&(face, d, u, v, n), img) in input {
        w.u8(face);
        for k in [d, u, v] {
            w.u16(k);
        }
        w.u8(n);
        let s = img.width();
        w.u8(s as u8);
        let first = img.get_pixel(0, 0);
        let solid = compact && img.pixels().all(|p| p == first);
        w.u8(solid as u8);
        if solid {
            w.bytes(&first.0);
        } else {
            mixed += 1;
            for y in 0..s + 2 {
                for x in 0..s + 2 {
                    w.bytes(&img.get_pixel(x.clamp(1, s) - 1, y.clamp(1, s) - 1).0);
                }
            }
        }
    }
    let raw = w.finish();
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(&raw).unwrap();
    let blob = z.finish().unwrap();
    let mut data = vec![];
    ZlibDecoder::new(&blob[..]).read_to_end(&mut data).unwrap();
    assert_eq!(data, raw);
    let mut r = Reader::new(&data);
    assert_eq!(r.take(4).unwrap(), b"LCHT");
    assert_eq!(r.u8().unwrap(), 1);
    let mut out = Charts::new();
    for _ in 0..r.u32().unwrap() {
        let key = (
            r.u8().unwrap(),
            r.u16().unwrap(),
            r.u16().unwrap(),
            r.u16().unwrap(),
            r.u8().unwrap(),
        );
        let s = u32::from(r.u8().unwrap());
        let img = match r.u8().unwrap() {
            1 => RgbaImage::from_pixel(s, s, Rgba(r.take(4).unwrap().try_into().unwrap())),
            0 => {
                let tile = RgbaImage::from_raw(
                    s + 2,
                    s + 2,
                    r.take(((s + 2).pow(2) * 4) as usize).unwrap().to_vec(),
                )
                .unwrap();
                for (x, y, p) in tile.enumerate_pixels() {
                    assert_eq!(p, tile.get_pixel(x.clamp(1, s), y.clamp(1, s)));
                }
                image::imageops::crop_imm(&tile, 1, 1, s, s).to_image()
            }
            _ => panic!("unknown chart layout"),
        };
        assert!(out.insert(key, img).is_none());
    }
    r.finish().unwrap();
    assert_eq!(&out, input);
    (out, raw.len(), blob.len(), mixed)
}

mod cost;

fn samples() -> [(&'static str, Rays); 4] {
    let bridge = scene(|[x, y, z]| match y {
        0 => block::SAND,
        1..=7 if x < 2 && (4..12).contains(&z) => block::STONE,
        8 if (4..12).contains(&z) => {
            if x == 7 {
                block::SNOW
            } else {
                block::JUNGLE_LOG
            }
        }
        _ => block::AIR,
    });
    let cave = scene(|[x, y, z]| match y {
        0 => block::GRASS,
        1..=9 if x == 0 || x == 15 || z == 15 => block::STONE,
        10 => {
            if z == 5 {
                block::SNOW
            } else {
                block::BASALT
            }
        }
        _ => block::AIR,
    });
    let steps = scene(|[x, y, z]| {
        if y > x / 2 {
            block::AIR
        } else if z % 3 == 0 {
            block::SNOW
        } else {
            block::STONE
        }
    });
    [
        ("bridge", bridge),
        ("cave", cave),
        ("steps", steps),
        ("terrain", terrain()),
    ]
}

#[test]
fn lod_charts() {
    for (name, rays) in samples() {
        let mut current = charts(&rays);
        let count: usize = rays.values().map(|h| h.len()).sum();
        assert_eq!(count, current.values().map(|p| p.len() / 4).sum::<usize>());
        let reference: BTreeMap<_, _> = current
            .iter()
            .map(|(&k, v)| (k, crate::texture::mipmap::generate(v)))
            .collect();
        for level in 2..=4 {
            let mut error = 0.;
            let mut pixels = 0;
            for (k, img) in &mut current {
                let end = img.width() - 1;
                let corners = [(0, 0), (end, 0), (0, end), (end, end)].map(|(x, y)| {
                    let [r, g, b, _] = img.get_pixel(x, y).0;
                    colors::linear([r, g, b])
                });
                if end > 0 {
                    *img = crate::texture::mipmap::generate(img).swap_remove(1);
                }
                let chain = &reference[k];
                assert_eq!(img, &chain[(level - 1).min(chain.len() - 1)]);
                for (x, y, p) in img.enumerate_pixels() {
                    let [r, g, b, _] = p.0;
                    let uv = |i| (i as f32 + 0.5) / img.width() as f32;
                    error += (colors::interpolate(corners, uv(x), uv(y))
                        - colors::linear([r, g, b]))
                    .abs()
                    .element_sum()
                        / 3.;
                    pixels += 1;
                }
            }
            let (_, _, full, _) = roundtrip(&current, false);
            let (decoded, raw, packed, mixed) = roundtrip(&current, true);
            let overlays: Charts = current
                .iter()
                .filter(|(_, img)| img.pixels().any(|p| p != img.get_pixel(0, 0)))
                .map(|(&k, v)| (k, v.clone()))
                .collect();
            assert_eq!(overlays.len(), mixed);
            let extra = if mixed == 0 {
                0
            } else {
                roundtrip(&overlays, false).2
            };
            println!(
                "{name} L{level} faces={count} charts={} mixed={mixed} vertex_mae={:.5} padded_z={full} hybrid_raw={raw} hybrid_z={packed} extra={extra}",
                current.len(),
                error / pixels as f32
            );
            current = decoded;
        }
    }
}
