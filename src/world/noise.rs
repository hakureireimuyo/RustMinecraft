//! Perlin 梯度噪声（2D）。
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
fn xorshift(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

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

        // Fisher-Yates 洗牌。seed|1 保证 rng 不会退化到 0
        let mut rng = seed | 1;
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
        let x2 = lerp(
            grad(ab, xf, yf - 1.0),
            grad(bb, xf - 1.0, yf - 1.0),
            u,
        );

        lerp(x1, x2, v) * std::f32::consts::SQRT_2
    }
}
