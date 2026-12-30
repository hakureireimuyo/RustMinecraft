//! Coordinates are in the light cache's local block space, not screen pixels.

use mc_content::block::GlassTint;

use super::layout::Field;

pub(crate) const CASES: [&str; 8] = [
    "local-x",
    "local-y",
    "local-z",
    "torches",
    "walls",
    "shuffled",
    "sun-up",
    "sun-slant",
];
pub(super) const RAYS: usize = 64 * 64;

#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(super) struct Ray {
    start: [f32; 4],
    // Point light position, or unit direction towards the sun.
    target: [f32; 4],
}

pub(super) fn ray([x, y, z]: [f32; 3], [a, b, c]: [f32; 3]) -> Ray {
    Ray {
        start: [x, y, z, 0.],
        target: [a, b, c, 0.],
    }
}

pub(super) struct Scene {
    pub field: Field,
    pub cells: Vec<([usize; 3], u32)>,
    pub rays: Vec<Ray>,
}

impl Scene {
    pub fn workload(name: &str) -> Self {
        let sun = name.starts_with("sun-");
        let mut cells = Vec::new();
        let mut rays = Vec::with_capacity(RAYS);
        for i in 0..RAYS {
            let (u, v) = (i % 64, i / 64);
            let (x, z) = (u + 24, v + 24);
            let tint = 1 + ((u / 4 + v / 4) % 4) as u32;
            if sun {
                for y in [16, 32, 48, 64] {
                    if (u + v + y / 16) % 3 != 0 {
                        cells.push(([u + 8, y, v + 8], tint));
                    }
                }
                let dir = if name == "sun-up" {
                    [0., 1., 0.]
                } else {
                    [0.48, 0.8, 0.36]
                };
                rays.push(ray([u as f32 + 8.5, 8.5, v as f32 + 8.5], dir));
            } else if name.starts_with("local-") {
                let axis = match name {
                    "local-x" => 0,
                    "local-y" => 1,
                    _ => 2,
                };
                let mut p = [48, x, z];
                p.rotate_right(axis);
                cells.push((p, 3 + tint));
                let mut a = p.map(|c| c as f32 + 0.5);
                a[axis] -= 5.;
                let mut b = a;
                b[axis] += 12.;
                rays.push(ray(a, b));
            } else {
                // A grid of 8x8 lamps. Each lamp receives a fan from the floor underneath.
                let lamp = |c: usize| (c / 8 * 8) as f32 + 4.5;
                rays.push(ray(
                    [x as f32 + 0.5, 46.5, z as f32 + 0.5],
                    [lamp(x), 56.5, lamp(z)],
                ));
                if name != "torches" && x % 8 == 3 {
                    for y in 48..55 {
                        let code = match z % 4 {
                            0 => 3,
                            1 => 1,
                            2 => 2,
                            _ => 3 + tint,
                        };
                        cells.push(([x, y, z], code));
                    }
                }
            }
        }
        if name == "shuffled" {
            // Same rays and walls, different neighbours in each workgroup.
            let ordered = rays;
            rays = (0..RAYS)
                .map(|i| ordered[i.reverse_bits() >> (usize::BITS - RAYS.ilog2())])
                .collect();
        }
        Self {
            field: if sun { Field::Sun } else { Field::Local },
            cells,
            rays,
        }
    }

    /// Hand-computed probes, separate from the measured workload.
    pub fn probes(field: Field) -> (Self, Vec<[f32; 4]>) {
        let [r, g, b] = GlassTint::Red.transmission();
        let one = [1.; 4];
        let dark = [0., 0., 0., 1.];
        let (cells, rays, expected) = match field {
            Field::Local => {
                let across = |y, z| ray([14.5, y, z], [18.5, y, z]);
                (
                    vec![
                        ([16, 7, 1], 3),
                        ([16, 7, 2], 1),
                        ([16, 7, 3], 2),
                        ([16, 7, 4], 3 + GlassTint::Red as u32),
                        ([18, 7, 5], 3),
                        ([15, 8, 6], 3),
                    ],
                    vec![
                        across(7.5, 0.5),
                        across(7.5, 1.5),
                        across(7.25, 2.5),
                        across(7.75, 2.5),
                        across(7.25, 3.5),
                        across(7.75, 3.5),
                        across(7.5, 4.5),
                        across(7.5, 5.5),
                        ray([15.5, 10.5, 6.5], [15.5, 6.5, 6.5]),
                    ],
                    vec![one, dark, dark, one, one, dark, [r, g, b, 1.], one, dark],
                )
            }
            Field::Sun => {
                let up = |x, y| ray([x, y, 15.5], [0., 1., 0.]);
                (
                    vec![
                        ([15, 15, 15], GlassTint::Red as u32),
                        ([15, 16, 15], GlassTint::Red as u32),
                    ],
                    vec![up(15.5, 14.), up(15.5, 16.5), up(16.5, 14.), up(15.02, 14.)],
                    vec![
                        [r * r, g * g, b * b, 0.],
                        [r.sqrt(), g.sqrt(), b.sqrt(), 0.],
                        [1., 1., 1., 0.],
                        [r * r, g * g, b * b, 1.],
                    ],
                )
            }
        };
        (Self { field, cells, rays }, expected)
    }
}
