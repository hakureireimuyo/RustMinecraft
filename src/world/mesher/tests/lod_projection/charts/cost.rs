//! Compare complete node costs on identical axis-aligned surfaces.
use super::*;
use crate::world::mesher::progressive;

fn geometry(rays: &Rays) -> (usize, usize, usize) {
    let mut planes = BTreeMap::new();
    for (&(face, u, v), hits) in rays {
        for (&depth, &id) in hits {
            let cells = planes.entry((face, depth)).or_insert_with(BTreeMap::new);
            cells.insert((usize::from(u), usize::from(v)), QuadKey::new(id));
        }
    }
    let mut builder = MeshBuilder::new([0; 3], true, crate::units::MAX_WORLD_HEIGHT);
    for ((face, depth), cells) in planes {
        let rows = cells.keys().map(|p| p.1).max().unwrap() + 1;
        let mut mask = vec![None; 16 * rows];
        for ((u, v), key) in cells {
            mask[16 * v + u] = Some(key);
        }
        builder.emit_plane(face, i32::from(depth), 0, 16, &mut mask);
    }
    let mesh = builder.finish();
    assert_eq!(
        mesh.faces as usize,
        rays.values().map(|h| h.len()).sum::<usize>()
    );
    let triangles: Vec<_> = mesh
        .indices
        .chunks_exact(3)
        .map(|indices| {
            let vertices = [0, 1, 2].map(|i| &mesh.vertices[indices[i] as usize]);
            let id = (vertices[0].packed >> Vertex::BLOCK_SHIFT) as BlockId;
            (vertices.map(|v| [v.pos[0], v.pos[1], v.pos[2]]), id)
        })
        .collect();
    let (raw, packed) = progressive::roundtrip(&triangles, 16);
    (triangles.len(), raw, packed)
}

fn linear(p: &Rgba<u8>) -> glam::Vec3 {
    let [r, g, b, _] = p.0;
    colors::linear([r, g, b])
}

mod predict;
mod selection;

fn measure(name: &str, rays: Rays) -> selection::Trial {
    let mut trial = selection::Trial::default();
    let exact = geometry(&rays);
    let mut base = rays.clone();
    let mut overlays = Charts::new();
    for (key, tile) in charts(&rays) {
        let (face, d, u, v, n) = key;
        let cell = |x, y| (face as usize, u + x, v + y);
        let mut ids = [0; 64];
        let mut votes = BTreeMap::new();
        for x in 0..u16::from(n) {
            for y in 0..u16::from(n) {
                let id = rays[&cell(x, y)][&d];
                ids[usize::from(y * n as u16 + x)] = id;
                *votes.entry(id).or_insert(0usize) += 1;
            }
        }
        trial.estimate.add(&ids[..usize::from(n).pow(2)], n.into());
        if votes.len() == 1 {
            continue;
        }
        let id = votes.into_iter().max_by_key(|&(_, count)| count).unwrap().0;
        for x in 0..u16::from(n) {
            for y in 0..u16::from(n) {
                *base.get_mut(&cell(x, y)).unwrap().get_mut(&d).unwrap() = id;
            }
        }
        overlays.insert(key, tile);
    }
    let reduced = geometry(&base);
    if overlays.is_empty() {
        assert_eq!(exact, reduced);
    }
    let reference: BTreeMap<_, _> = overlays
        .iter()
        .map(|(&k, v)| (k, crate::texture::mipmap::generate(v)))
        .collect();
    for level in 2..=4 {
        for tile in overlays.values_mut() {
            if tile.width() > 1 {
                *tile = crate::texture::mipmap::generate(tile).swap_remove(1);
            }
        }
        let (decoded, raw, packed, _) = if overlays.is_empty() {
            (Charts::new(), 0, 0, 0)
        } else {
            roundtrip(&overlays, true)
        };
        let mut errors = [0f64; 2];
        let mut filtered = [0f64; 2];
        let mut count = 0;
        for (key, img) in &decoded {
            let &(face, d, u, v, _) = key;
            let chain = &reference[key];
            assert_eq!(img, &chain[(level - 1).min(chain.len() - 1)]);
            let id = base[&(face as usize, u, v)][&d];
            let constant = colors::linear(block::info(id).color);
            let scale = chain[0].width() / img.width();
            // Reference each footprint directly in linear light, without intermediate rounding.
            for (x, y, pixel) in img.enumerate_pixels() {
                let choices = [constant, linear(pixel)];
                let mut sum = glam::Vec3::ZERO;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let source = linear(chain[0].get_pixel(x * scale + dx, y * scale + dy));
                        sum += source;
                        for (i, c) in choices.into_iter().enumerate() {
                            errors[i] += (source - c).abs().element_sum() as f64 / 3.;
                        }
                        count += 1;
                    }
                }
                let area = (scale * scale) as f32;
                for (i, c) in choices.into_iter().enumerate() {
                    filtered[i] += (sum - c * area).abs().element_sum() as f64 / 3.;
                }
            }
        }
        let average = |e: f64| e / count.max(1) as f64;
        let detail = errors.map(average);
        let footprint = filtered.map(average);
        if name == "checker" {
            assert!(footprint[1] < 0.005 && footprint[0] > 0.3);
            assert!(reduced.2 + packed < exact.2);
        }
        if name == "split" {
            assert!(exact.2 < reduced.2 + packed);
        }
        println!("{name} L{level} exact={exact:?} base={reduced:?} charts={} units={count} extra={packed} total_raw={} total_z={} detail={detail:.5?} footprint={footprint:.5?}",decoded.len(),reduced.1+raw,reduced.2+packed);
        trial.cost[level - 2] = [exact.2, reduced.2 + packed];
        overlays = decoded;
    }
    trial
}

#[test]
fn lod_chart_cost() {
    let mut report = selection::Report::default();
    for (name, rays) in samples() {
        report.record(name, measure(name, rays));
    }
    for (name, pattern) in [("line", 0), ("split", 1), ("checker", 2), ("mosaic", 3)] {
        let mut rays = Rays::new();
        for u in 0..16 {
            for v in 0..16 {
                let snow = match pattern {
                    0 => u == 5 || v == 5,
                    1 => u >= 7,
                    2 => (u + v) % 2 == 0,
                    _ => (u * 37 + v * 19 + u * v * 7) % 101 < 38,
                };
                rays.entry((2, u, v))
                    .or_default()
                    .insert(1, if snow { block::SNOW } else { block::BASALT });
            }
        }
        report.record(name, measure(name, rays));
    }
    report.print("original");
}
