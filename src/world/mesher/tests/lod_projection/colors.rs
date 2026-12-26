use super::*;
use glam::Vec3;
use image::{Rgba, RgbaImage};

pub(super) fn linear(rgb: [u8; 3]) -> Vec3 {
    Vec3::from_array(rgb.map(|v| {
        let c = f32::from(v) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }))
}

pub(super) fn interpolate([a, b, c, d]: [Vec3; 4], x: f32, y: f32) -> Vec3 {
    // Split the surface along the (0,0) to (1,1) diagonal.
    a * (1. - x.max(y)) + b * (x - y).max(0.) + c * (y - x).max(0.) + d * x.min(y)
}

// Start at the first unclaimed face so a patch can cross the global 8-cell grid.
fn patches(rays: &Rays) -> Vec<BTreeMap<(u16, u16), [u8; 3]>> {
    let mut planes = BTreeMap::<_, BTreeMap<_, _>>::new();
    for (&(face, u, v), hits) in rays {
        for (&depth, &id) in hits {
            planes
                .entry((face, depth))
                .or_default()
                .insert((u, v), block::info(id).color);
        }
    }
    let mut result = Vec::new();
    for plane in planes.values_mut() {
        while let Some((&(u, v), _)) = plane.first_key_value() {
            let cells = (0..8).flat_map(|x| (0..8).map(move |y| (x, y)));
            if cells
                .clone()
                .all(|(x, y)| plane.contains_key(&(u + x, v + y)))
            {
                result.push(
                    cells
                        .map(|(x, y)| ((x, y), plane.remove(&(u + x, v + y)).unwrap()))
                        .collect(),
                );
            } else {
                plane.remove(&(u, v));
            }
        }
    }
    result
}

pub(super) fn compare(name: &str, rays: &Rays) {
    let surfaces = patches(rays);
    let patches = surfaces.len();
    assert!(patches > 0);
    if name == "bridge" {
        for id in [block::GRASS, block::JUNGLE_LOG, block::SAND] {
            assert!(
                surfaces
                    .iter()
                    .any(|p| p.values().all(|&rgb| rgb == block::info(id).color))
            );
        }
    }
    let mut uniform = 0;
    let mut errors = [0f32; 3];
    let mut mixed = 0;
    for p in &surfaces {
        let color = |x, y| linear(p[&(x, y)]);
        let corners = [color(0, 0), color(7, 0), color(0, 7), color(7, 7)];
        let mean = p.values().map(|&rgb| linear(rgb)).sum::<Vec3>() / 64.;
        let src = RgbaImage::from_fn(8, 8, |x, y| {
            let [r, g, b] = p[&(x as u16, y as u16)];
            Rgba([r, g, b, 255])
        });
        let chain = crate::texture::mipmap::generate(&src);
        let tile = &chain[1];
        if tile.pixels().all(|q| q == tile.get_pixel(0, 0)) {
            uniform += 1;
        } else {
            mixed += 1;
        }
        for (x, y, texel) in tile.enumerate_pixels() {
            let (i, j) = (2 * x as u16, 2 * y as u16);
            let reference =
                (color(i, j) + color(i + 1, j) + color(i, j + 1) + color(i + 1, j + 1)) * 0.25;
            let vertex = interpolate(corners, (x as f32 + 0.5) / 4., (y as f32 + 0.5) / 4.);
            let [r, g, b, _] = texel.0;
            for (e, sample) in errors.iter_mut().zip([mean, vertex, linear([r, g, b])]) {
                *e += (sample - reference).abs().element_sum() / 3.;
            }
        }
    }
    let mae = errors.map(|e| e / (patches * 16) as f32);
    println!("{name} patches={patches} uniform={uniform} mixed={mixed} linear_mae={mae:?}");
    assert!(mae[2] < 0.005);
    if name == "house" || name == "slope" {
        assert!(mae[1] > mae[2]);
    }
}
