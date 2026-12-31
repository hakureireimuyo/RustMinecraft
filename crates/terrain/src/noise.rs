//! 确定性 Perlin 梯度噪声：统一复用 [`nature_core::noise::Perlin`]，保证自然场与地形体素采样逐位一致。

pub use nature_core::noise::Perlin;
