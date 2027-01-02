//! Reproducible inputs. No renderer handles, light lists or GPU cache formats here.

use std::collections::BTreeMap;

use content::block::{self, BlockId};
use glam::Vec3;
use terrain::{
    coords::ChunkPos,
    terrain::{Terrain, TerrainConfig},
};

pub(crate) const LOCAL_SCENES: [&str; 4] = ["atrium", "courtyard", "walls", "cave"];
pub(crate) const SCENES: [&str; 5] = ["atrium", "courtyard", "walls", "cave", "ridge"];

pub(super) struct Fixture {
    pub blocks: BTreeMap<[i32; 3], BlockId>,
    pub eye: Vec3,
    pub target: Vec3,
}

impl Fixture {
    pub fn new(scene: &str) -> Self {
        match scene {
            "atrium" => Self::atrium(),
            "courtyard" | "walls" => Self::courtyard(scene == "walls"),
            "cave" => Self::cave(),
            "ridge" => Self::ridge(),
            _ => unreachable!("validated scene"),
        }
    }

    fn floor(eye: Vec3, target: Vec3) -> Self {
        let mut blocks = BTreeMap::new();
        for x in 0..64 {
            for z in 0..64 {
                blocks.insert([x, 5, z], block::STONE);
            }
        }
        Self {
            blocks,
            eye,
            target,
        }
    }

    // Same lamp spacing and near camera on both sides of the occlusion control.
    fn courtyard(walls: bool) -> Self {
        let target = Vec3::new(32.5, 6., 32.5);
        let mut f = Self::floor(target + Vec3::new(0., 9. * 0.65, 9.), target);
        for x in (24..40).step_by(2) {
            for z in (24..40).step_by(2) {
                f.blocks.insert([x, 6, z], block::TORCH);
            }
        }
        if walls {
            for z in 25..39 {
                f.blocks.insert([31, 6, z], block::STONE);
                f.blocks.insert([35, 6, z], block::RED_STAINED_GLASS);
            }
        }
        f
    }

    fn atrium() -> Self {
        let mut f = Self::floor(Vec3::new(33.5, 12.5, 45.5), Vec3::new(32., 9., 29.));
        let blocks = &mut f.blocks;
        for x in 18..=46 {
            for z in 16..=41 {
                if x == 18 || x == 46 || z == 16 {
                    for y in 6..19 {
                        blocks.insert([x, y, z], block::SANDSTONE);
                    }
                }
                if x <= 23 || x >= 41 || z <= 20 {
                    blocks.insert([x, 11, z], block::LIMESTONE);
                }
                if x % 7 == 4 || z % 8 == 0 {
                    blocks.insert([x, 19, z], block::BASALT);
                } else if (24..=39).contains(&x) && z <= 36 {
                    let tint = [
                        block::BLUE_STAINED_GLASS,
                        block::GLASS,
                        block::RED_STAINED_GLASS,
                    ];
                    blocks.insert([x, 19, z], tint[(x as usize / 5 + z as usize / 8) % 3]);
                }
            }
        }
        for x in [22, 42] {
            for z in [20, 28, 36] {
                for y in 6..19 {
                    blocks.insert([x, y, z], block::GRANITE);
                }
                for y in [8, 15] {
                    blocks.insert([x, y, z], block::GLOWSTONE);
                }
            }
        }
        for x in [21, 25, 29, 35, 39, 43] {
            for z in [22, 26, 30, 34, 38] {
                let y = if x == 21 || x == 43 { 12 } else { 6 };
                blocks.insert([x, y, z], block::TORCH);
            }
        }
        for x in 30..=34 {
            for step in 0..12 {
                let z = 32 - step;
                for y in 6..6 + step / 2 {
                    blocks.insert([x, y, z], block::LIMESTONE);
                }
                let id = if step % 2 == 0 {
                    block::STONE_SLAB
                } else {
                    block::STONE
                };
                blocks.insert([x, 6 + step / 2, z], id);
            }
        }
        f
    }

    fn cave() -> Self {
        let page = ChunkPos::from_block(2311, -3888);
        let (ox, oz) = page.origin();
        let surface = Terrain::new(TerrainConfig::from_seed(42)).generate_surface(page);
        let mut blocks = BTreeMap::new();
        for x in 0..16 {
            for z in 0..16 {
                for y in 63..89 {
                    let id = surface.get(x, y, z);
                    if id != block::AIR {
                        blocks.insert([ox + x as i32, y as i32, oz + z as i32], id);
                    }
                }
            }
        }
        // Place lamps on exposed rock without filling the cavity or changing its shape.
        for x in [2, 6, 10, 14] {
            for z in [2, 6, 10, 14] {
                for y in (63..82).rev() {
                    let p = [ox + x, y, oz + z];
                    if blocks.contains_key(&p) && !blocks.contains_key(&[p[0], y + 1, p[2]]) {
                        blocks.insert(p, block::GLOWSTONE);
                        break;
                    }
                }
            }
        }
        let eye = Vec3::new(ox as f32 + 7.5, 75.5, oz as f32 + 0.5);
        Self {
            blocks,
            eye,
            target: eye + Vec3::new(0., -2., 9.),
        }
    }

    // Distant jagged ridge blocking a low sunrise (-X) with saddles straddling the solar elevation.
    fn ridge() -> Self {
        let mut blocks = BTreeMap::new();
        for x in -116_i32..=12 {
            for z in -64_i32..=104 {
                blocks.insert([x, 5, z], block::STONE);
            }
        }
        // Main horizon ridge at x = -108..-88 spanning the full FOV, with peaks and notches around z = 20.
        for x in -108_i32..=-88 {
            let depth_t = (10 - (x + 98).abs()).max(0);
            for z in -60_i32..=100 {
                let p0 = 26.0 * (-(z + 24) as f32 * (z + 24) as f32 / 340.0).exp();
                let p1 = 29.0 * (-(z - 4) as f32 * (z - 4) as f32 / 150.0).exp();
                let p2 = 31.0 * (-(z - 36) as f32 * (z - 36) as f32 / 180.0).exp();
                let p3 = 25.0 * (-(z - 72) as f32 * (z - 72) as f32 / 360.0).exp();
                let jag = (((z * 7 + x * 3).rem_euclid(5)) - 2) as f32 * 0.9;
                let crest = (13.5 + p0.max(p1).max(p2).max(p3) + jag) as i32 + depth_t * 2 / 3;
                for y in 6..=crest.max(7) {
                    let mat = if y + 2 >= crest {
                        block::LIMESTONE
                    } else {
                        block::STONE
                    };
                    blocks.insert([x, y, z], mat);
                }
            }
        }
        // Midground spur on the left so sunbeams through the central saddle cross a dark foreground slope.
        for x in -48_i32..=-34 {
            let dx = (7 - (x + 41).abs()).max(0);
            for z in 25_i32..=66 {
                let rise = ((z - 25) * 19 / 41).min(19);
                let top = 7 + rise + dx / 2;
                for y in 6..=top {
                    blocks.insert([x, y, z], block::GRANITE);
                }
            }
        }
        let eye = Vec3::new(4.5, 11.5, 29.5);
        let target = Vec3::new(-96.0, 20.0, 20.0);
        Self {
            blocks,
            eye,
            target,
        }
    }
}
