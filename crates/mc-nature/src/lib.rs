//! 世界底层自然骨架：静态自然属性基础分布（[`foundation`]）与限定空间动态环境演化（[`dynamic`]）。
//!
//! 本 crate 位于工作区最底层，只通过纯数据结构协议向上游地形（`mc-terrain`）与天空渲染（`minecraft::render::sky`）交付连续场采样结果；
//! 同时通过 [`domain`] 中的有界网格、通道枚举与参数结构体，支持在观测工具中对不可见属性做高倍查看与局部试调。

pub mod domain;
pub mod dynamic;
pub mod foundation;
pub mod noise;

pub use domain::{BoundedDomain, FieldGrid, FieldStats, NatureModel};
pub use dynamic::{
    AirMode, DAY_CYCLE_SECONDS, DynamicChannel, DynamicOverride, DynamicParams, DynamicSample,
    EnvironmentSite, VolcanicHeat, YEAR_DAYS,
};
pub use foundation::{
    BIOME_COUNT, Biome, BiomeWeights, FoundationChannel, FoundationParams, FoundationSample,
};
pub use noise::Perlin;

/// `t` 在 `lo..hi` 之间做三次缓动，范围外钳制到 `0.0..=1.0`。
#[inline]
pub fn smoothstep(t: f32, lo: f32, hi: f32) -> f32 {
    let x = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 单位区间 `0..1` 上的三次缓动。
#[inline]
pub fn smoothstep01(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
