//! 确定性 Perlin 梯度噪声（供自然属性场、动态锋面与地形生成共用）。

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

const SQRT_HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[inline]
fn grad(hash: u8, x: f32, y: f32) -> f32 {
    match hash & 7 {
        0 => x,
        1 => -x,
        2 => y,
        3 => -y,
        4 => (x + y) * SQRT_HALF,
        5 => (x - y) * SQRT_HALF,
        6 => (-x + y) * SQRT_HALF,
        _ => (-x - y) * SQRT_HALF,
    }
}

#[inline]
fn grad3(hash: u8, x: f32, y: f32, z: f32) -> f32 {
    let (a, b) = match (hash >> 2) % 3 {
        0 => (x, y),
        1 => (x, z),
        _ => (y, z),
    };
    let a = if hash & 1 == 0 { a } else { -a };
    let b = if hash & 2 == 0 { b } else { -b };
    (a + b) * SQRT_HALF
}

#[inline]
fn xorshift(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

#[derive(Clone)]
pub struct Perlin {
    /// 512 项：前 256 是 0..255 的随机排列，后 256 是它的副本。
    perm: [u8; 512],
}

impl Perlin {
    pub fn new(seed: u32) -> Self {
        let mut p = [0u8; 256];
        for (i, v) in p.iter_mut().enumerate() {
            *v = i as u8;
        }

        // Fisher-Yates 洗牌。零种子使用非零初始状态。
        let mut rng = if seed == 0 { 0xA341_316C } else { seed };
        for i in (1..256).rev() {
            rng = xorshift(rng);
            let j = (rng as usize) % (i + 1);
            p.swap(i, j);
        }

        let mut perm = [0u8; 512];
        for i in 0..512 {
            perm[i] = p[i & 255];
        }
        Self { perm }
    }

    /// 二维梯度噪声采样，值域约 `[-1, 1]`。
    pub fn get(&self, x: f32, y: f32) -> f32 {
        let xi = x.floor();
        let yi = y.floor();
        let xf = x - xi;
        let yf = y - yi;

        let xi = (xi as i32 & 255) as usize;
        let yi = (yi as i32 & 255) as usize;

        let u = fade(xf);
        let v = fade(yf);

        let a = self.perm[xi] as usize + yi;
        let b = self.perm[xi + 1] as usize + yi;

        let aa = self.perm[a];
        let ab = self.perm[a + 1];
        let ba = self.perm[b];
        let bb = self.perm[b + 1];

        let x1 = lerp(grad(aa, xf, yf), grad(ba, xf - 1.0, yf), u);
        let x2 = lerp(grad(ab, xf, yf - 1.0), grad(bb, xf - 1.0, yf - 1.0), u);

        lerp(x1, x2, v) * std::f32::consts::SQRT_2
    }

    /// 三维梯度噪声采样。
    pub fn get3(&self, x: f32, y: f32, z: f32) -> f32 {
        let (ix, iy, iz) = (x.floor(), y.floor(), z.floor());
        let (x, y, z) = (x - ix, y - iy, z - iz);
        let (ix, iy, iz) = (
            (ix as i32 & 255) as usize,
            (iy as i32 & 255) as usize,
            (iz as i32 & 255) as usize,
        );
        let u = fade(x);
        let v = fade(y);
        let plane = |dz: usize| {
            let row = |dy: usize| {
                let dot = |dx: usize| {
                    let a = self.perm[ix + dx] as usize + iy + dy;
                    let hash = self.perm[self.perm[a] as usize + iz + dz];
                    grad3(hash, x - dx as f32, y - dy as f32, z - dz as f32)
                };
                lerp(dot(0), dot(1), u)
            };
            lerp(row(0), row(1), v)
        };
        lerp(plane(0), plane(1), fade(z))
    }

    /// 归一化分形布朗运动（fBm）。
    pub fn fbm(&self, x: f32, y: f32, octaves: u32, lacunarity: f32, persistence: f32) -> f32 {
        let mut sum = 0.0;
        let mut norm = 0.0;
        let mut amp = 1.0;
        let mut freq = 1.0;
        let mut offset = 0.0;

        for _ in 0..octaves {
            sum += self.get(x * freq + offset, y * freq - offset) * amp;
            norm += amp;
            amp *= persistence;
            freq *= lacunarity;
            offset += 37.13;
        }

        if norm > 0.0 { sum / norm } else { 0.0 }
    }
}
