//! 确定性 Perlin 梯度噪声：统一复用 [`mc_nature::noise::Perlin`]，保证自然场与地形体素采样逐位一致。

pub use mc_nature::noise::Perlin;
