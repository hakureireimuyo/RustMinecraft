//! 限定空间观测域（[`BoundedDomain`]）、二维场测量网格（[`FieldGrid`]）与统一模型句柄（[`NatureModel`]）。
//!
//! 专为“母机精度高于产品”设计：无需生成任何体素区块或启动 3D 渲染器，
//! 即可在任意有界空间区域与时间序列上直接采样、对比、切剖面和统计自然基底与动态环境场。

use crate::dynamic::{
    self, AirMode, DynamicChannel, DynamicOverride, DynamicParams, DynamicSample, EnvironmentSite,
};
use crate::foundation::{self, Biome, FoundationChannel, FoundationParams, FoundationSample};
use crate::noise::Perlin;

/// 显式划定的二维有界观测窗口（单位：世界米/方块）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundedDomain {
    pub center_x: f32,
    pub center_z: f32,
    /// 半边长（米）；窗口覆盖 `[center - half_extent, center + half_extent]`。
    pub half_extent: f32,
    /// 单边采样点数（至少为 2）。
    pub resolution: usize,
}

impl BoundedDomain {
    pub fn new(center_x: f32, center_z: f32, half_extent: f32, resolution: usize) -> Self {
        assert!(
            half_extent > 0.0 && half_extent.is_finite(),
            "观测窗口半径必须为有限正数: {half_extent}"
        );
        assert!(resolution >= 2, "观测窗口单边分辨率至少为 2: {resolution}");
        Self {
            center_x,
            center_z,
            half_extent,
            resolution,
        }
    }

    #[inline]
    pub fn step(&self) -> f32 {
        (2.0 * self.half_extent) / (self.resolution - 1) as f32
    }

    #[inline]
    pub fn coords(&self, ix: usize, iz: usize) -> (f32, f32) {
        let step = self.step();
        let x = self.center_x - self.half_extent + ix as f32 * step;
        let z = self.center_z - self.half_extent + iz as f32 * step;
        (x, z)
    }
}

/// 二维标量场统计分布摘要。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FieldStats {
    pub min: f32,
    pub p10: f32,
    pub p50: f32,
    pub p90: f32,
    pub max: f32,
    pub mean: f32,
}

/// 限定空间上的单通道连续采样网格。
#[derive(Clone, Debug, PartialEq)]
pub struct FieldGrid {
    pub domain: BoundedDomain,
    pub values: Vec<f32>,
}

impl FieldGrid {
    #[inline]
    pub fn get(&self, ix: usize, iz: usize) -> f32 {
        self.values[iz * self.domain.resolution + ix]
    }

    /// 计算当前场减去基线场的逐点差值场 `Δ = self - baseline`，用于精确衡量参数修改或时间演化的影响。
    pub fn diff(&self, baseline: &Self) -> Self {
        assert_eq!(
            self.domain.resolution, baseline.domain.resolution,
            "差值比较要求相同网格分辨率"
        );
        let values = self
            .values
            .iter()
            .zip(&baseline.values)
            .map(|(a, b)| a - b)
            .collect();
        Self {
            domain: self.domain,
            values,
        }
    }

    /// 提取指定行 `iz` 的东西向一维横截面 `(x, value)`。
    pub fn row_profile(&self, iz: usize) -> Vec<(f32, f32)> {
        let n = self.domain.resolution;
        assert!(iz < n, "行索引越界: {iz} >= {n}");
        (0..n)
            .map(|ix| {
                let (x, _) = self.domain.coords(ix, iz);
                (x, self.get(ix, iz))
            })
            .collect()
    }

    /// 计算分位数与均值摘要。
    pub fn stats(&self) -> FieldStats {
        if self.values.is_empty() {
            return FieldStats::default();
        }
        let mut sorted: Vec<f32> = self
            .values
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        if sorted.is_empty() {
            return FieldStats::default();
        }
        sorted.sort_by(|a, b| a.total_cmp(b));
        let n = sorted.len();
        let sum: f64 = sorted.iter().map(|&v| v as f64).sum();
        let pick = |q: usize| sorted[(n - 1) * q / 100];
        FieldStats {
            min: sorted[0],
            p10: pick(10),
            p50: pick(50),
            p90: pick(90),
            max: sorted[n - 1],
            mean: (sum / n as f64) as f32,
        }
    }
}

/// 统一承载种子、基础分布参数与动态环境参数的可观测/可修改世界自然模型。
#[derive(Clone)]
pub struct NatureModel {
    pub seed: u32,
    pub forced_biome: Option<Biome>,
    pub foundation: FoundationParams,
    pub dynamic: DynamicParams,
    pub overrides: DynamicOverride,
    noise: Perlin,
}

impl NatureModel {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            forced_biome: None,
            foundation: FoundationParams::default(),
            dynamic: DynamicParams::default(),
            overrides: DynamicOverride::default(),
            noise: Perlin::new(seed),
        }
    }

    pub fn with_seed(&mut self, seed: u32) {
        self.seed = seed;
        self.noise = Perlin::new(seed);
    }

    pub fn noise(&self) -> &Perlin {
        &self.noise
    }

    /// 采样单点静态自然属性基底。
    pub fn sample_foundation(&self, x: f32, z: f32) -> FoundationSample {
        foundation::sample_with(&self.noise, &self.foundation, x, z, self.forced_biome)
    }

    /// 基于静态自然基底直接采样单点单时刻的完整动态环境（无需生成体素区块）。
    pub fn sample_dynamic(&self, mode: AirMode, x: f32, z: f32, elapsed: f32) -> DynamicSample {
        let f = self.sample_foundation(x, z);
        let site: EnvironmentSite = dynamic::sample_site_from_foundation(
            &self.noise,
            &self.dynamic,
            &self.overrides,
            &f,
            x,
            z,
            elapsed,
        );
        // `sample_site_from_foundation` 已经应用过一次 `overrides` 偏移；这里传默认 override 避免重复叠加偏移。
        let locked = DynamicOverride {
            temperature_offset_c: 0.0,
            humidity_offset: 0.0,
            front_offset: 0.0,
            winter_lock: self.overrides.winter_lock,
            rain_lock: self.overrides.rain_lock,
        };
        dynamic::evaluate_with(&self.dynamic, &locked, mode, elapsed, site)
    }

    /// 在限定空间窗口上批量采样任意静态自然属性通道。
    pub fn foundation_grid(&self, domain: BoundedDomain, channel: FoundationChannel) -> FieldGrid {
        let n = domain.resolution;
        let mut values = Vec::with_capacity(n * n);
        for iz in 0..n {
            for ix in 0..n {
                let (x, z) = domain.coords(ix, iz);
                let sample = self.sample_foundation(x, z);
                values.push(channel.extract(&sample));
            }
        }
        FieldGrid { domain, values }
    }

    /// 在限定空间窗口与指定时刻上批量采样任意动态环境通道。
    pub fn dynamic_grid(
        &self,
        domain: BoundedDomain,
        mode: AirMode,
        elapsed: f32,
        channel: DynamicChannel,
    ) -> FieldGrid {
        let n = domain.resolution;
        let mut values = Vec::with_capacity(n * n);
        for iz in 0..n {
            for ix in 0..n {
                let (x, z) = domain.coords(ix, iz);
                let sample = self.sample_dynamic(mode, x, z, elapsed);
                values.push(channel.extract(&sample));
            }
        }
        FieldGrid { domain, values }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_domain_tracks_parameter_modification_and_front_propagation() {
        let domain = BoundedDomain::new(0.0, 0.0, 8192.0, 33);
        let mut model = NatureModel::new(42);
        let base_rain = model.foundation_grid(domain, FoundationChannel::Rainfall);

        model.foundation.rain_shadow_loss = 0.60;
        let stronger_shadow = model.foundation_grid(domain, FoundationChannel::Rainfall);
        let delta = stronger_shadow.diff(&base_rain).stats();
        assert!(
            delta.min < -0.05,
            "increasing rain_shadow_loss should dry leeward zones: {delta:?}"
        );
        assert!(delta.max <= 1e-6);

        let front_t0 = model.dynamic_grid(domain, AirMode::Auto, 0.0, DynamicChannel::Front);
        let front_t1 = model.dynamic_grid(domain, AirMode::Auto, 21_600.0, DynamicChannel::Front);
        let front_shift = front_t1.diff(&front_t0).stats();
        assert!(
            front_shift.max - front_shift.min > 0.2,
            "weather front should move across bounded space over 6 hours: {front_shift:?}"
        );
    }
}
