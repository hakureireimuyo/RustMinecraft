//! 独立光照计算原型：天空光与方块光各占 4 bit，按 32³ 体积压缩存储。
//!
//! 先逐列计算垂直通天天空光，再用有界队列向 6 邻格松弛传播；方块光从状态模型
//! 显式定义的局部光源开始做同样传播。常量层只保存 1 字节，密集层每层保存
//! `width * depth` 字节，因此 32³ 体积在完全展开时为 32 KiB。

use std::collections::VecDeque;

use super::block::{BlockId, Medium, StateId};

pub const LIGHT_VOLUME_SIZE: usize = 32;
pub const LIGHT_LEVEL_MAX: u8 = 15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightLevels {
    pub sky: u8,
    pub block: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightBuildStats {
    pub pushes: usize,
    pub max_queue: usize,
    pub sky_cells: usize,
    pub block_cells: usize,
}

#[derive(Clone, Debug)]
enum Layer {
    Uniform(u8),
    Dense(Vec<u8>),
}

impl Layer {
    fn get(&self, x: usize, z: usize, width: usize) -> u8 {
        match self {
            Self::Uniform(value) => *value,
            Self::Dense(data) => data[z * width + x],
        }
    }

    fn get_mut(&mut self, x: usize, z: usize, width: usize, depth: usize) -> &mut u8 {
        if matches!(self, Self::Uniform(_)) {
            let value = match *self {
                Self::Uniform(value) => value,
                Self::Dense(_) => unreachable!(),
            };
            *self = Self::Dense(vec![value; width * depth]);
        }
        match self {
            Self::Dense(data) => &mut data[z * width + x],
            Self::Uniform(_) => unreachable!(),
        }
    }

    fn byte_size(&self) -> usize {
        match self {
            Self::Uniform(_) => 1,
            Self::Dense(data) => data.len(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct LightField {
    width: usize,
    height: usize,
    depth: usize,
    layers: Vec<Layer>,
    version: u64,
    stats: LightBuildStats,
}

impl LightField {
    pub fn new(size: [usize; 3]) -> Self {
        let [width, height, depth] = size;
        Self {
            width,
            height,
            depth,
            layers: vec![Layer::Uniform(0); height],
            version: 0,
            stats: LightBuildStats::default(),
        }
    }

    pub fn volume_32() -> Self {
        Self::new([LIGHT_VOLUME_SIZE; 3])
    }

    pub fn size(&self) -> [usize; 3] {
        [self.width, self.height, self.depth]
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn stats(&self) -> LightBuildStats {
        self.stats
    }

    pub fn packed_byte_size(&self) -> usize {
        self.layers.iter().map(Layer::byte_size).sum()
    }

    pub fn dense_byte_size(&self) -> usize {
        self.width * self.height * self.depth
    }

    pub fn uniform_layer_count(&self) -> usize {
        self.layers
            .iter()
            .filter(|layer| matches!(layer, Layer::Uniform(_)))
            .count()
    }

    pub fn get(&self, local: [i32; 3]) -> LightLevels {
        let [x, y, z] = local;
        if x < 0
            || y < 0
            || z < 0
            || x as usize >= self.width
            || y as usize >= self.height
            || z as usize >= self.depth
        {
            return LightLevels::default();
        }
        let packed = self.layers[y as usize].get(x as usize, z as usize, self.width);
        LightLevels {
            sky: packed & 0x0f,
            block: packed >> 4,
        }
    }

    pub fn set_sky(&mut self, local: [i32; 3], level: u8) {
        self.write(local, |packed| (packed & 0xf0) | (level & 0x0f));
    }

    pub fn set_block(&mut self, local: [i32; 3], level: u8) {
        self.write(local, |packed| (packed & 0x0f) | ((level & 0x0f) << 4));
    }

    fn write(&mut self, local: [i32; 3], update: impl FnOnce(u8) -> u8) {
        let [x, y, z] = local;
        if x < 0
            || y < 0
            || z < 0
            || x as usize >= self.width
            || y as usize >= self.height
            || z as usize >= self.depth
        {
            return;
        }
        let cell = self.layers[y as usize].get_mut(
            x as usize,
            z as usize,
            self.width,
            self.depth,
        );
        *cell = update(*cell);
    }

    pub fn fill(&mut self, levels: LightLevels) {
        let packed = (levels.sky & 0x0f) | ((levels.block & 0x0f) << 4);
        self.layers = vec![Layer::Uniform(packed); self.height];
    }

    pub fn compress(&mut self) {
        for layer in &mut self.layers {
            if let Layer::Dense(data) = layer {
                let first = data.first().copied().unwrap_or(0);
                if data.iter().all(|&value| value == first) {
                    *layer = Layer::Uniform(first);
                }
            }
        }
    }

    /// 按世界坐标原点把方块体素求解为完整的天空光与方块光场。
    pub fn solve(
        &mut self,
        origin: [i32; 3],
        voxels: impl Fn([i32; 3]) -> BlockId,
    ) -> LightBuildStats {
        self.solve_states(origin, |p| {
            StateId::default_for(voxels(p)).expect("registered block")
        })
    }

    pub fn solve_states(
        &mut self,
        origin: [i32; 3],
        voxels: impl Fn([i32; 3]) -> StateId,
    ) -> LightBuildStats {
        let (w, h, d) = (self.width, self.height, self.depth);
        let count = w * h * d;
        let mut attenuation = vec![0u8; count];
        let mut emission = vec![0u8; count];
        for y in 0..h {
            for z in 0..d {
                for x in 0..w {
                    let world = [
                        origin[0] + x as i32,
                        origin[1] + y as i32,
                        origin[2] + z as i32,
                    ];
                    let model = voxels(world).resolve().model;
                    let index = (y * d + z) * w + x;
                    attenuation[index] = match model.medium {
                        Medium::Clear | Medium::Glass(_) => 0,
                        Medium::Foliage => 1,
                        Medium::Ice | Medium::Water => 2,
                        Medium::Solid => LIGHT_LEVEL_MAX,
                    };
                    // This 4-bit field resolves only the brightest source per cell.
                    let intensity = model
                        .active_lights()
                        .iter()
                        .map(|light| light.intensity)
                        .fold(0.0, f32::max);
                    emission[index] =
                        (intensity.min(1.0) * f32::from(LIGHT_LEVEL_MAX)).round() as u8;
                }
            }
        }

        let mut sky = vec![0u8; count];
        for z in 0..d {
            for x in 0..w {
                let mut level = LIGHT_LEVEL_MAX;
                for y in (0..h).rev() {
                    let index = (y * d + z) * w + x;
                    let att = attenuation[index];
                    if att >= LIGHT_LEVEL_MAX {
                        level = 0;
                    } else {
                        level = level.saturating_sub(att);
                    }
                    sky[index] = level;
                }
            }
        }

        let mut stats = LightBuildStats::default();
        let mut queue = VecDeque::new();
        for (index, &level) in sky.iter().enumerate() {
            if level > 0 {
                queue.push_back(index);
            }
        }
        stats.max_queue = queue.len();
        stats.pushes = stats.max_queue;
        propagate(&mut sky, &attenuation, &mut queue, &mut stats, w, h, d);

        let mut block_light = vec![0u8; count];
        for (index, &level) in emission.iter().enumerate() {
            if level > 0 {
                block_light[index] = level;
                queue.push_back(index);
            }
        }
        stats.max_queue = stats.max_queue.max(queue.len());
        stats.pushes += queue.len();
        propagate(
            &mut block_light,
            &attenuation,
            &mut queue,
            &mut stats,
            w,
            h,
            d,
        );

        stats.sky_cells = sky.iter().filter(|&&value| value > 0).count();
        stats.block_cells = block_light
            .iter()
            .filter(|&&value| value > 0)
            .count();
        self.stats = stats;

        self.layers.clear();
        self.layers.reserve(h);
        for y in 0..h {
            let mut data = Vec::with_capacity(w * d);
            for z in 0..d {
                for x in 0..w {
                    let index = (y * d + z) * w + x;
                    data.push((block_light[index] << 4) | sky[index]);
                }
            }
            let first = data.first().copied().unwrap_or(0);
            if data.iter().all(|&value| value == first) {
                self.layers.push(Layer::Uniform(first));
            } else {
                self.layers.push(Layer::Dense(data));
            }
        }
        self.version = self.version.wrapping_add(1);
        stats
    }
}

fn propagate(
    levels: &mut [u8],
    attenuation: &[u8],
    queue: &mut VecDeque<usize>,
    stats: &mut LightBuildStats,
    w: usize,
    h: usize,
    d: usize,
) {
    const NEIGHBORS: [[i32; 3]; 6] = [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ];
    while let Some(index) = queue.pop_front() {
        let level = levels[index];
        if level <= 1 {
            continue;
        }
        let x = index % w;
        let z = (index / w) % d;
        let y = index / (w * d);
        for [dx, dy, dz] in NEIGHBORS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            let nz = z as i32 + dz;
            if nx < 0
                || ny < 0
                || nz < 0
                || nx as usize >= w
                || ny as usize >= h
                || nz as usize >= d
            {
                continue;
            }
            let nindex = (ny as usize * d + nz as usize) * w + nx as usize;
            let att = attenuation[nindex];
            if att >= LIGHT_LEVEL_MAX {
                continue;
            }
            let next = level.saturating_sub(1).saturating_sub(att);
            if next > levels[nindex] {
                levels[nindex] = next;
                queue.push_back(nindex);
                stats.pushes += 1;
                stats.max_queue = stats.max_queue.max(queue.len());
            }
        }
    }
}

#[cfg(test)]
#[path = "light/tests.rs"]
mod tests;
