//! 世界底层自然骨架：静态自然属性基础分布（[`foundation`]）与限定空间动态环境演化（[`dynamic`]）。
//!
//! 本 crate 位于整个工作区最底层，不依赖体素、文件系统、窗口或 GPU。
//! 地形生成（`mc-terrain`）与天空渲染（`minecraft::render::sky`）分别将这里的空间基底场与时空动态场物化为几何与光学表象；
//! 专用观测与调参工位则直接通过 [`domain`] 中的有界网格、通道枚举与参数表以高于游戏本体的精度观测和修改这套系统。

pub mod binary;
pub mod domain;
pub mod dynamic;
pub mod foundation;
pub mod noise;
pub mod part;

pub use domain::{BoundedDomain, FieldGrid, FieldStats, NatureModel};
pub use dynamic::{
    AirMode, DAY_CYCLE_SECONDS, DynamicChannel, DynamicOverride, DynamicParams, DynamicSample,
    EnvironmentSite, VolcanicHeat, YEAR_DAYS,
};
pub use foundation::{
    BIOME_COUNT, Biome, BiomeWeights, FoundationChannel, FoundationParams, FoundationSample,
};
pub use noise::Perlin;
pub use part::{DynamicPart, FoundationPart};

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
