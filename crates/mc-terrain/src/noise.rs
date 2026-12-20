//! Perlin 梯度噪声（2D 地表与 3D 密度场）。
//!
//! # 为什么不用「正弦叠加」
//!
//! 之前的地形是 `sin(x*a) + sin(z*b)` 这类叠加。它有两个硬伤：
//!
//! 1. **各向异性**：x 和 z 分开算再相加，等值线会出现网格/菱形纹理，
//!    走近了能看出「规律的格子」。
//! 2. **只有平滑起伏**：正弦相加永远是圆润的丘，出不来山脊线和河谷。
//!
//! # 梯度噪声怎么做的
//!
//! Perlin 噪声的思路和正弦完全不同：不是「在空间上取正弦」，而是
//! **在每个整数格点上随机放一个方向向量（梯度），然后做插值**。
//!
//! ```text
//!   (0,1)          (1,1)
//!     ↘              ↙          ← 每个格点一个随机方向的梯度
//!      ·  p(x,y)  ·             ← 采样点：算「到四个角的向量」和「角上梯度」的点积
//!     ↗              ↘
//!   (0,0)          (1,0)
//! ```
//!
//! 四个角各得一个标量（点积），然后两两插值得到结果。这带来两个性质：
//!
//! - **格点上的值恒为 0**（向量 `p - corner` 是零向量，点积必然为 0）
//! - 但**格点之间的形状由梯度决定**，所以整体是各向同性的「起伏」，
//!   没有正弦那种方向偏好
//!
//! # 三个实现细节
//!
//! 1. **置换表**：用一个 0..255 的随机排列当哈希，`perm[perm[x] + y]`
//!    两层哈希就能得到一个伪随机字节，比真随机数快得多。
//!    表重复一遍（512 项）是为了省掉 `% 256`。
//!
//! 2. **五次多项式 fade**：`6t⁵ - 15t⁴ + 10t³`。它满足
//!    `f(0)=0, f(1)=1, f'(0)=f'(1)=0`，也就是**接缝处一阶导连续**。
//!    如果用线性插值会看到明显的格子棱线，用三次（smoothstep）能看到轻微方格，
//!    五次是 Perlin 自己选的「刚好够」。
//!
//! 3. **格点零点**：因为整数格点上值恒为 0，如果采样频率正好让整格坐标落在格点上，
//!    就会出现规则的「等高线网格」。所以调用方要加一个非整数偏移。

/// 五次多项式插值权重
#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 8 个方向的单位梯度点积。
///
/// 必须**归一化**：4 个轴对齐方向长度 1，4 个对角线方向长度 √2，
/// 如果直接 `x + y` 会引入方向性的幅度偏差（斜着走更「陡」）。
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
    /// 512 项：前 256 是 0..255 的随机排列，后 256 是它的副本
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

    /// 采样，返回约 `[-1, 1]`。
    ///
    /// 单位梯度下 2D Perlin 的理论范围是 `±√2/2 ≈ ±0.707`（在格心取到），
    /// 乘 `√2` 拉回 `[-1, 1]`，这样各层的振幅可以直接按「正弦的振幅」来写。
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

    /// 分形布朗运动（fractional Brownian motion）：多八度噪声叠加。
    ///
    /// # 三个参数
    ///
    /// - `octaves`：叠几层。每多一层就多一级细节，代价是多一次 `get()`。
    /// - `lacunarity`：频率倍数，通常 `2.0` —— 每层特征尺度减半。
    /// - `persistence`：振幅衰减，通常 `0.5`。
    ///   这个参数**直接控制粗糙度**，是最值得调的一个：
    ///
    ///   ```text
    ///   0.3 → 低频占绝对主导，地形平缓圆润，像被水磨过
    ///   0.5 → 经典分形，山体既有大轮廓又有细节
    ///   0.7 → 高频强烈，看起来布满锯齿，接近「噪声感」
    ///   ```
    ///
    /// # 为什么要除以总振幅
    ///
    /// 不归一化的话，改 `octaves` 或 `persistence` 会连带改变输出幅度，
    /// 地形高度参数就得跟着重调。归一化之后输出始终在 `[-1, 1]` 量级，
    /// 「起伏多大」和「多粗糙」变成两个独立旋钮。
    ///
    /// 这正好治掉了第 1 步那个 1.9 倍的魔法数：
    /// 归一化后 fBm 的标准差约为 `0.15`（不是 0.7），所以振幅要按这个来算。
    ///
    /// # 每层加不同的偏移
    ///
    /// 同一张置换表在 2 倍频下采样时，不同八度的格点会重合，
    /// 叠加出可见的周期性条纹。给每层加一个互不相同的偏移就能打散。
    /// （`37.13` 是质数感的任意小数，只要不接近整数就行。）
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
