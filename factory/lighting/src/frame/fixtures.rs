//! Reproducible inputs. No renderer handles, light lists or GPU cache formats here.

use std::collections::BTreeMap;

use glam::Vec3;
use mc_content::block::{self, BlockId};
use mc_terrain::{
    coords::ChunkPos,
    terrain::{Terrain, TerrainConfig},
};

pub(crate) const SCENES: [&str; 4] = ["atrium", "courtyard", "walls", "cave"];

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
}
