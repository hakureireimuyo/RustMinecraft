use super::{Biome, Terrain, block, climate};
use crate::vertex::Vertex;

impl Terrain {
    // 近景每页只取四角，远景在瓦片网格点直接取值。世界对齐保证相邻页共边。
    pub(in crate::world) fn cover_weights(&self, x: i32, z: i32) -> [f32; 3] {
        let weights = climate::weights(&self.noise, x as f32, z as f32);
        [Biome::Desert, Biome::Alpine, Biome::Volcanic].map(|biome| weights.get(biome))
    }
}

impl crate::world::World {
    pub(crate) fn tint_tile(&self, origin: [i32; 3], vertices: &mut [Vertex]) {
        let crate::world::TerrainSource::Generated { terrain, .. } = self.terrain.as_ref() else {
            return;
        };
        for vertex in vertices {
            if vertex.has_ground_cover() {
                let x = origin[0] + i32::from(vertex.pos[0]);
                let z = origin[2] + i32::from(vertex.pos[2]);
                vertex.set_cover(terrain.cover_weights(x, z));
            }
        }
    }
}

impl Vertex {
    pub(in crate::world) fn has_ground_cover(&self) -> bool {
        (self.packed >> 8) as u16 == block::GRASS
    }

    // 单轴过渡用 8 位避免大坡面出现等高色带。多轴混合保留三通道。
    // 草地在火山权重 0.85 前结束，灰土通道的 13..15 留作单轴标识。
    pub(in crate::world) fn set_cover(&mut self, weights: [f32; 3]) {
        let [dry, cold, ash] = weights;
        let climate = if cold == 0.0 && ash == 0.0 {
            0xd00 | (dry * 255.0).round() as u16
        } else if dry == 0.0 && ash == 0.0 {
            0xe00 | (cold * 255.0).round() as u16
        } else if dry == 0.0 && cold == 0.0 {
            0xf00 | (ash * 255.0).round() as u16
        } else {
            (dry * 15.0).round() as u16
                | (((cold * 15.0).round() as u16) << 4)
                | (((ash * 12.0).round() as u16) << 8)
        };
        let forest = (self.pos[3] * 63 + 127) / 255;
        self.pos[3] = climate | ((forest & 15) << 12);
        self.packed |= u32::from(forest >> 4) << 6;
    }
}
