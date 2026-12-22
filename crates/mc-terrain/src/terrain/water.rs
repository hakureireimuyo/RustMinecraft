use super::density::smoothstep;
use super::{
    CavePolicy, Habitat, Perlin, ReliefInfo, SolidSpan, Surface, block, push_material_span,
};

// All heights are exclusive, just like SolidSpan::end.
const SEA: f32 = 100.0;
const DROP: f32 = 12.0;

pub struct Drainage {
    bend: f32,
    u: f32,
    v: f32,
    ocean: f32,
    lake: f32,
    river: f32,
    runoff: f32,
    pub valley: f32,
}

impl Drainage {
    #[cfg(test)]
    pub fn sample(noise: &Perlin, x: f32, z: f32, runoff: f32, plateau: f32) -> Self {
        Self::sample_with(
            noise,
            &super::climate::FoundationParams::default(),
            x,
            z,
            runoff,
            plateau,
        )
    }

    pub fn sample_with(
        noise: &Perlin,
        foundation: &super::climate::FoundationParams,
        x: f32,
        z: f32,
        runoff: f32,
        plateau: f32,
    ) -> Self {
        let bend = noise.get(x / 125.0 - 17.6, z / 125.0 + 6.3);
        let u = x + 38.0 * bend;
        let v = z + 26.0 * noise.get(x / 165.0 + 9.8, z / 165.0 - 13.2);
        let ocean = super::climate::ocean_with(noise, foundation, u, v) * (1.0 - plateau);
        let basin = noise.get(u / 290.0 + 23.5, v / 290.0 - 7.1);
        let lake = smoothstep(basin, 0.28, 0.48) * runoff;
        let course = noise.get(u / 420.0 - 46.3, v / 420.0 + 18.7).abs();
        let river = 1.0 - smoothstep(course, 0.02, 0.12 + 0.03 * bend);

        let valley = 1.0 - smoothstep(course, 0.025, 0.23);
        Self {
            bend,
            u,
            v,
            ocean,
            lake,
            river,
            runoff,
            valley,
        }
    }
}

pub fn shape(noise: &Perlin, sample: super::biomes::BiomeSample, height: usize) -> ReliefInfo {
    let land = sample.height;
    let Drainage {
        bend,
        u,
        v,
        ocean,
        lake,
        river,
        runoff,
        ..
    } = sample.drainage;
    let lowland = 1.0 - smoothstep(land, 119.0, 145.0);
    let mut bed = land;
    let mut level = SEA;
    if river > 0.0 && lowland > 0.0 {
        // The upper reach meets the lower pool at a lip. Lower the bed slightly
        // upstream of the lip so the exposed vertical curtain is water, not rock.
        let upland = noise.get(u / 560.0 + 7.3, v / 560.0 - 31.9);
        let shelf = smoothstep(upland, 0.18, 0.27);
        // Taper the shelf before the mouth so the river cannot raise an
        // isolated strip of water above a lake or the open sea.
        let inland = 1.0 - smoothstep(ocean.max(lake), 0.0, 0.18);
        let upper = smoothstep(land, 112.0, 117.0) * inland * runoff;
        let channel = SEA - 6.0 + 1.8 * bend + DROP * upper * shelf;
        let lip = upper * smoothstep(upland, 0.09, 0.15);
        let incision = (land - channel).clamp(0.0, 24.0 + 3.0 * lip);
        bed -= incision * river * lowland * runoff;
        if upland > 0.16 && upper > 0.0 {
            level += DROP * upper;
        }
    }
    bed -= (bed - (SEA - 11.0 + 3.0 * bend)).clamp(0.0, 22.0) * lake * lowland;
    bed += (SEA - 25.0 + 7.0 * bend - bed) * ocean;
    // 只在世界顶部缓和极端峰值，保留主峰和次峰的高度差。
    if bed > 1650.0 {
        let excess = bed - 1650.0;
        bed = 1650.0 + 340.0 * excess / (340.0 + excess);
    }
    // 矮世界压缩高海拔部分，保持低地、水位和山峰之间的相对高差。
    let ceiling = height as f32 - 24.0;
    if ceiling < 1990.0 && bed > 300.0 {
        bed = 300.0 + (bed - 300.0) * ((ceiling - 300.0) / 1690.0);
    }
    let mut info = ReliefInfo {
        water_level: 0,
        height: (bed.round() as usize).clamp(1, height - 1),
        cave_policy: sample.cave_policy,
        surface: sample.surface,
        biome: sample.biome,
        habitat: sample.habitat,
    };
    let top = level.round() as usize;
    if info.height < top {
        info.water_level = top;
        info.cave_policy = CavePolicy::UndergroundOnly { min_cover: 12 };
        info.habitat = Habitat::default();
        info.surface = if ocean > 0.2 {
            Surface::Sand
        } else if lake > 0.3 || info.biome == super::Biome::Marsh {
            Surface::Clay
        } else {
            Surface::Gravel
        };
    } else if land - bed > 1.0 && info.height <= top + 2 {
        info.surface = if ocean > 0.15 {
            Surface::Sand
        } else {
            Surface::Gravel
        };
        info.habitat = Habitat::default();
    }
    info
}

pub fn fill(spans: &mut Vec<SolidSpan>, info: &ReliefInfo) {
    if info.water_level > info.height {
        push_material_span(
            spans,
            info.height,
            info.water_level,
            block::WATER,
            Surface::Bare,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coords::ChunkPos;
    use crate::terrain::{Terrain, TerrainConfig};

    #[test]
    fn water_beds_and_levels_match_in_near_and_far_columns() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        for (x, z, bed) in [
            (-2272, -12288, Surface::Sand),
            (12128, -11520, Surface::Clay),
            (12160, -11200, Surface::Gravel),
        ] {
            let pos = ChunkPos::from_block(x, z);
            let page = terrain.generate_surface(pos);
            let column = page.column(ChunkPos::local_x(x), ChunkPos::local_z(z));
            let i = column.iter().position(|s| s.base == block::WATER).unwrap();
            let water = column[i];
            assert_eq!(column[i - 1].surface, bed);
            assert_eq!(column[i - 1].end, water.start);
            assert!(water.start < water.end);
            assert!(terrain.plant_site(x as f32, z as f32).is_none());
            for step in [1, 2, 4, 8, 16, 32, 64, 128] {
                let mut far = Vec::new();
                terrain.sample_far_column(x as f32, z as f32, step, &mut far);
                let index = far.iter().position(|s| *s == water).unwrap();
                let floor = far[index - 1];
                assert_eq!(floor.surface, bed);
                assert_eq!(floor.end, water.start);
                assert!(floor.end - floor.start >= 12, "step={step} ({x},{z})");
            }
        }
    }

    #[test]
    fn open_sea_stays_level_where_a_river_crosses_it() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let mut checked = 0;
        for z in (-4096..4096).step_by(64) {
            for x in (-4096..4096).step_by(64) {
                let (x, z) = (x as f32, z as f32);
                let drainage = Drainage::sample(&terrain.noise, x, z, 1.0, 0.0);
                if drainage.ocean > 0.8 && drainage.river > 0.0 {
                    let site = terrain.relief_info(x, z);
                    if site.water_level > 0 {
                        assert_eq!(site.water_level, SEA as usize);
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn waterfall_connects_the_upper_reach_to_a_lower_pool() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let reach: Vec<_> = (-10252..=-10240)
            .map(|x| terrain.relief_info(x as f32, -7808.0))
            .collect();
        assert!(reach.windows(2).any(|pair| {
            pair[0].water_level == SEA as usize
                && pair[1].water_level == (SEA + DROP) as usize
                && pair[1].height < pair[0].water_level
        }));
    }
}
