//! 自然属性基础分布函数（静态连续空间场）。
//!
//! 按地球物理因果链计算：
//! `构造域扭曲 → 大陆隆起与褶皱 → 纬度辐射与盛行风偏转 → 上风向地形抬升与雨影 →`
//! `海洋水汽暴露 → 基底均温 / 长期降水 / 有效土壤湿度 → 岩性省与九类群系连续权重`。
//!
//! 所有控制常数均显式收敛于 [`FoundationParams`]，所有中间物理量均保留在 [`FoundationSample`] 中，
//! 支持通过 [`FoundationChannel`] 逐层独立观测、对比与参数微调。

use crate::noise::Perlin;
use crate::smoothstep;

pub const BIOME_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome {
    Plains,
    Desert,
    Karst,
    Alpine,
    Volcanic,
    Steppe,
    Forest,
    Marsh,
    Badlands,
}

impl Biome {
    pub const ALL: [Self; BIOME_COUNT] = [
        Self::Plains,
        Self::Desert,
        Self::Karst,
        Self::Alpine,
        Self::Volcanic,
        Self::Steppe,
        Self::Forest,
        Self::Marsh,
        Self::Badlands,
    ];

    const DOMINANT_ORDER: [Self; BIOME_COUNT] = [
        Self::Volcanic,
        Self::Alpine,
        Self::Desert,
        Self::Steppe,
        Self::Karst,
        Self::Plains,
        Self::Forest,
        Self::Marsh,
        Self::Badlands,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Plains => "plains",
            Self::Desert => "desert",
            Self::Karst => "karst",
            Self::Alpine => "alpine",
            Self::Volcanic => "volcanic",
            Self::Steppe => "steppe",
            Self::Forest => "forest",
            Self::Marsh => "marsh",
            Self::Badlands => "badlands",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|biome| biome.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiomeWeights {
    values: [f32; BIOME_COUNT],
}

impl BiomeWeights {
    pub fn from_values(values: [f32; BIOME_COUNT]) -> Self {
        Self { values }
    }

    pub fn single(biome: Biome) -> Self {
        let mut values = [0.0; BIOME_COUNT];
        values[biome.index()] = 1.0;
        Self { values }
    }

    pub fn values(self) -> [f32; BIOME_COUNT] {
        self.values
    }

    pub fn get(self, biome: Biome) -> f32 {
        self.values[biome.index()]
    }

    pub fn sum(self) -> f32 {
        self.values.iter().sum()
    }

    /// 相等时按 `DOMINANT_ORDER` 取优先级最高的群系。
    pub fn dominant(self) -> (Biome, f32) {
        let mut best = Biome::DOMINANT_ORDER[0];
        let mut max = self.get(best);
        for biome in Biome::DOMINANT_ORDER.into_iter().skip(1) {
            let value = self.get(biome);
            if value > max {
                best = biome;
                max = value;
            }
        }
        (best, max)
    }
}

/// 静态自然属性基础分布的可调参数表。
///
/// `Default` 与线上世界生成参数逐项一致，保证不改参数时所有世界种子与缓存结果完全不变。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoundationParams {
    pub warp_scale: f32,
    pub warp_amp: f32,
    pub continent_scale: f32,
    pub continent_uplift_gain: f32,
    pub uplift_scale: f32,
    pub coast_scale: f32,
    pub moisture_scale: f32,
    pub province_scale: f32,
    pub latitude_half_period: f32,
    pub longitude_period: f32,
    pub orographic_rise_gain: f32,
    pub rain_shadow_loss: f32,
    pub latitude_cooling: f32,
    pub elevation_lapse_rate: f32,
    pub soil_temp_evaporation: f32,
    pub volcanic_ramp: (f32, f32),
    /// 干旱带与湿润草本带的土壤水分阈值；保持不相交以留出半干旱干草原带。
    pub desert_edge: (f32, f32),
    pub grass_edge: (f32, f32),
}

impl Default for FoundationParams {
    fn default() -> Self {
        Self {
            warp_scale: 3400.0,
            warp_amp: 900.0,
            continent_scale: 36000.0,
            continent_uplift_gain: 0.38,
            uplift_scale: 11500.0,
            coast_scale: 1900.0,
            moisture_scale: 9000.0,
            province_scale: 15000.0,
            latitude_half_period: 32768.0,
            longitude_period: 65536.0,
            orographic_rise_gain: 0.26,
            rain_shadow_loss: 0.24,
            latitude_cooling: 0.56,
            elevation_lapse_rate: 0.004,
            soil_temp_evaporation: 0.15,
            volcanic_ramp: (0.19, 0.43),
            desert_edge: (0.22, 0.37),
            grass_edge: (0.46, 0.58),
        }
    }
}

/// 单点静态自然基底的全链路采样快照，完整保留中间因果量供独立观测。
#[derive(Clone, Copy, Debug)]
pub struct FoundationSample {
    pub warped_x: f32,
    pub warped_z: f32,
    pub continent: f32,
    pub fold: f32,
    pub uplift: f32,
    pub alpine_range: f32,
    pub highland_core: f32,
    pub hills: f32,
    pub relief: f32,
    pub base_elevation: f32,
    pub latitude: f32,
    pub wind_drift: f32,
    pub upwind_near: f32,
    pub upwind_barrier: f32,
    pub orographic_rise: f32,
    pub rain_shadow: f32,
    pub coast: f32,
    pub ocean: f32,
    pub upwind_marine: f32,
    pub marine_exposure: f32,
    pub temperature: f32,
    pub vapor: f32,
    pub rainfall: f32,
    pub soil: f32,
    pub volcanic_province: f32,
    pub limestone: f32,
    pub plateau: f32,
    pub cloud_moisture: f32,
    pub weights: BiomeWeights,
}

/// 可独立枚举和成像的静态自然属性通道。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundationChannel {
    Continent,
    Uplift,
    AlpineRange,
    HighlandCore,
    BaseElevation,
    Latitude,
    WindDrift,
    OrographicRise,
    RainShadow,
    Ocean,
    MarineExposure,
    Temperature,
    Vapor,
    Rainfall,
    SoilMoisture,
    Limestone,
    VolcanicProvince,
    Plateau,
    CloudMoisture,
    DominantBiomeIndex,
    DominantWeight,
    BiomeWeight(Biome),
}

impl FoundationChannel {
    pub const CORE: [Self; 21] = [
        Self::Continent,
        Self::Uplift,
        Self::AlpineRange,
        Self::HighlandCore,
        Self::BaseElevation,
        Self::Latitude,
        Self::WindDrift,
        Self::OrographicRise,
        Self::RainShadow,
        Self::Ocean,
        Self::MarineExposure,
        Self::Temperature,
        Self::Vapor,
        Self::Rainfall,
        Self::SoilMoisture,
        Self::Limestone,
        Self::VolcanicProvince,
        Self::Plateau,
        Self::CloudMoisture,
        Self::DominantBiomeIndex,
        Self::DominantWeight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Continent => "continent",
            Self::Uplift => "uplift",
            Self::AlpineRange => "alpine_range",
            Self::HighlandCore => "highland_core",
            Self::BaseElevation => "base_elevation",
            Self::Latitude => "latitude",
            Self::WindDrift => "wind_drift",
            Self::OrographicRise => "orographic_rise",
            Self::RainShadow => "rain_shadow",
            Self::Ocean => "ocean",
            Self::MarineExposure => "marine_exposure",
            Self::Temperature => "temperature",
            Self::Vapor => "vapor",
            Self::Rainfall => "rainfall",
            Self::SoilMoisture => "soil_moisture",
            Self::Limestone => "limestone",
            Self::VolcanicProvince => "volcanic_province",
            Self::Plateau => "plateau",
            Self::CloudMoisture => "cloud_moisture",
            Self::DominantBiomeIndex => "dominant_biome",
            Self::DominantWeight => "dominant_weight",
            Self::BiomeWeight(biome) => biome.name(),
        }
    }

    pub fn extract(self, sample: &FoundationSample) -> f32 {
        match self {
            Self::Continent => sample.continent,
            Self::Uplift => sample.uplift,
            Self::AlpineRange => sample.alpine_range,
            Self::HighlandCore => sample.highland_core,
            Self::BaseElevation => sample.base_elevation,
            Self::Latitude => sample.latitude,
            Self::WindDrift => sample.wind_drift,
            Self::OrographicRise => sample.orographic_rise,
            Self::RainShadow => sample.rain_shadow,
            Self::Ocean => sample.ocean,
            Self::MarineExposure => sample.marine_exposure,
            Self::Temperature => sample.temperature,
            Self::Vapor => sample.vapor,
            Self::Rainfall => sample.rainfall,
            Self::SoilMoisture => sample.soil,
            Self::Limestone => sample.limestone,
            Self::VolcanicProvince => sample.volcanic_province,
            Self::Plateau => sample.plateau,
            Self::CloudMoisture => sample.cloud_moisture,
            Self::DominantBiomeIndex => sample.weights.dominant().0.index() as f32,
            Self::DominantWeight => sample.weights.dominant().1,
            Self::BiomeWeight(biome) => sample.weights.get(biome),
        }
    }
}

fn eval_uplift(noise: &Perlin, params: &FoundationParams, x: f32, z: f32) -> (f32, f32, f32) {
    let fold = noise.get(
        x / params.uplift_scale + 31.4,
        z / params.uplift_scale - 17.2,
    );
    let continent = noise.get(
        x / params.continent_scale + 4.0,
        z / params.continent_scale - 7.0,
    );
    let uplift = params.continent_uplift_gain * smoothstep(continent, 0.08, 0.46) - fold;
    (continent, fold, uplift)
}

#[inline]
fn alpine_weight(lift: f32) -> f32 {
    1.0 - smoothstep(-lift, -0.24, 0.04)
}

#[inline]
fn coast_field(noise: &Perlin, coast_scale: f32, x: f32, z: f32) -> f32 {
    noise.get(x / coast_scale + 41.04, z / coast_scale + 32.06)
}

pub fn ocean(noise: &Perlin, x: f32, z: f32) -> f32 {
    ocean_with(noise, &FoundationParams::default(), x, z)
}

pub fn ocean_with(noise: &Perlin, params: &FoundationParams, x: f32, z: f32) -> f32 {
    smoothstep(coast_field(noise, params.coast_scale, x, z), 0.18, 0.55)
}

pub fn plateau(weights: BiomeWeights) -> f32 {
    smoothstep(
        weights.get(Biome::Alpine) + weights.get(Biome::Volcanic),
        0.52,
        0.96,
    )
}

pub fn marine_exposure(noise: &Perlin, x: f32, z: f32, weights: BiomeWeights) -> f32 {
    marine_exposure_with(noise, &FoundationParams::default(), x, z, weights)
}

pub fn marine_exposure_with(
    noise: &Perlin,
    params: &FoundationParams,
    x: f32,
    z: f32,
    weights: BiomeWeights,
) -> f32 {
    // 海岸在完全淹没前就有海洋水汽输入，高原内部排除海洋。
    smoothstep(coast_field(noise, params.coast_scale, x, z), 0.17, 0.47) * (1.0 - plateau(weights))
}

fn cloud_moisture_from_parts(
    rainfall: f32,
    soil: f32,
    marine_exposure: f32,
    weights: BiomeWeights,
) -> f32 {
    let dry =
        weights.get(Biome::Desert) + weights.get(Biome::Badlands) + weights.get(Biome::Volcanic);
    let inland = 0.20 + 0.50 * rainfall + 0.20 * soil;
    let land_vapor = inland * (1.0 - 0.96 * dry);
    land_vapor + (1.0 - land_vapor) * marine_exposure
}

pub fn precipitation_with(
    params: &FoundationParams,
    vapor: f32,
    elevation: f32,
    upwind: f32,
    barrier: f32,
) -> (f32, f32, f32) {
    let rise = (elevation - upwind) / 100.0;
    let shadow = (barrier - elevation).max(0.0) / 100.0;
    let rain = (vapor + params.orographic_rise_gain * rise - params.rain_shadow_loss * shadow)
        .clamp(0.0, 1.0);
    (rise, shadow, rain)
}

pub fn weights(noise: &Perlin, x: f32, z: f32) -> BiomeWeights {
    weights_with(noise, x, z, None)
}

pub fn weights_with(noise: &Perlin, x: f32, z: f32, forced: Option<Biome>) -> BiomeWeights {
    sample(noise, x, z, forced).weights
}

pub fn sample(noise: &Perlin, x: f32, z: f32, forced: Option<Biome>) -> FoundationSample {
    sample_with(noise, &FoundationParams::default(), x, z, forced)
}

/// 按指定参数采样单点静态自然属性基底。
pub fn sample_with(
    noise: &Perlin,
    params: &FoundationParams,
    x: f32,
    z: f32,
    forced: Option<Biome>,
) -> FoundationSample {
    if let Some(biome) = forced {
        let soil = match biome {
            Biome::Desert | Biome::Badlands => 0.15,
            Biome::Steppe | Biome::Karst => 0.40,
            Biome::Forest | Biome::Marsh => 0.85,
            _ => 0.60,
        };
        let weights = BiomeWeights::single(biome);
        let plateau_val = plateau(weights);
        let coast_val = coast_field(noise, params.coast_scale, x, z);
        let ocean_val = smoothstep(coast_val, 0.18, 0.55);
        let marine_exp = smoothstep(coast_val, 0.17, 0.47) * (1.0 - plateau_val);
        let cloud_moisture = cloud_moisture_from_parts(soil, soil, marine_exp, weights);
        let alpine_flag = if biome == Biome::Alpine { 1.0 } else { 0.0 };
        let base_elevation = 114.0 + 101.0 * alpine_flag;
        return FoundationSample {
            warped_x: x,
            warped_z: z,
            continent: 0.0,
            fold: 0.0,
            uplift: 0.0,
            alpine_range: alpine_flag,
            highland_core: alpine_flag,
            hills: 0.0,
            relief: 0.0,
            base_elevation,
            latitude: 0.0,
            wind_drift: 0.0,
            upwind_near: base_elevation,
            upwind_barrier: base_elevation,
            orographic_rise: 0.0,
            rain_shadow: 0.0,
            coast: coast_val,
            ocean: ocean_val,
            upwind_marine: marine_exp,
            marine_exposure: marine_exp,
            temperature: if biome == Biome::Alpine { 0.1 } else { 0.7 },
            vapor: soil,
            rainfall: soil,
            soil,
            volcanic_province: if biome == Biome::Volcanic { 1.0 } else { 0.0 },
            limestone: if biome == Biome::Karst { 1.0 } else { 0.0 },
            plateau: plateau_val,
            cloud_moisture,
            weights,
        };
    }

    let wx =
        x + params.warp_amp * noise.get(x / params.warp_scale + 13.7, z / params.warp_scale - 21.4);
    let wz =
        z + params.warp_amp * noise.get(x / params.warp_scale - 37.2, z / params.warp_scale + 19.6);

    let latitude = (z * (std::f32::consts::PI / params.latitude_half_period))
        .sin()
        .abs();
    let longitude = x * (std::f32::consts::TAU / params.longitude_period);
    let drift = 0.35 * longitude.sin() + 0.2 * latitude;

    let (continent, fold, lift) = eval_uplift(noise, params, wx, wz);
    let range = alpine_weight(lift);
    let highland_core = smoothstep(lift, 0.24, 0.48);
    let hills = noise.get(wx / 2350.0 + 17.3, wz / 2350.0 - 9.6);
    let relief = 17.0 * hills;
    let elevation = 114.0 + 101.0 * range + relief;

    let upwind = |distance: f32| {
        let u = wx - distance;
        let v = wz - distance * drift;
        let (_, _, up_lift) = eval_uplift(noise, params, u, v);
        114.0
            + 101.0 * alpine_weight(up_lift)
            + 17.0 * noise.get(u / 2350.0 + 17.3, v / 2350.0 - 9.6)
    };
    let near = upwind(1100.0);
    let barrier = near.max(upwind(3100.0));

    let coast_val = coast_field(noise, params.coast_scale, x, z);
    let ocean_val = smoothstep(coast_val, 0.18, 0.55);
    let upwind_marine = smoothstep(
        coast_field(noise, params.coast_scale, x - 900.0, z - 900.0 * drift),
        0.02,
        0.48,
    );

    let temperature = (0.93
        - params.latitude_cooling * latitude
        - params.elevation_lapse_rate * (elevation - 110.0))
        .clamp(0.0, 1.0);
    let transport = noise.get(
        wx / params.moisture_scale - 58.7,
        wz / params.moisture_scale + 26.9,
    );
    let vapor = 0.58 + 0.86 * transport + 0.16 * upwind_marine - 0.09 * latitude;
    let (orographic_rise, rain_shadow, rainfall) =
        precipitation_with(params, vapor, elevation, near, barrier);
    let soil =
        (rainfall - params.soil_temp_evaporation * temperature - 0.06 * hills).clamp(0.0, 1.0);

    let province = noise.get(
        wx / params.province_scale + 12.8,
        wz / params.province_scale - 44.6,
    );
    let volcanic = smoothstep(province, params.volcanic_ramp.0, params.volcanic_ramp.1);
    let free = 1.0 - volcanic;
    let alpine = free * range;
    let warm = (free - alpine).max(0.0);
    let arid = 1.0 - smoothstep(soil, params.desert_edge.0, params.desert_edge.1);
    let green = smoothstep(soil, params.grass_edge.0, params.grass_edge.1);
    let dry = warm * arid;
    let semi = warm * (1.0 - arid - green).max(0.0);
    let wet = warm * green;

    let rock = noise.get(wx / 1750.0 - 31.6, wz / 1750.0 + 64.8);
    let limestone = smoothstep(rock, 0.01, 0.32) * smoothstep(elevation, 110.0, 121.0);
    let karst = semi * limestone * (1.0 - smoothstep(soil, 0.35, 0.49));
    let badlands = dry * smoothstep(hills, 0.08, 0.38);
    let marsh = wet * smoothstep(soil, 0.60, 0.81) * (1.0 - smoothstep(hills, -0.36, -0.08));
    let forest = (wet - marsh) * smoothstep(soil, 0.53, 0.78);
    let weights = BiomeWeights::from_values([
        wet - marsh - forest,
        dry - badlands,
        karst,
        alpine,
        volcanic,
        semi - karst,
        forest,
        marsh,
        badlands,
    ]);
    let plateau_val = plateau(weights);
    let marine_exp = smoothstep(coast_val, 0.17, 0.47) * (1.0 - plateau_val);
    let cloud_moisture = cloud_moisture_from_parts(rainfall, soil, marine_exp, weights);

    FoundationSample {
        warped_x: wx,
        warped_z: wz,
        continent,
        fold,
        uplift: lift,
        alpine_range: range,
        highland_core,
        hills,
        relief,
        base_elevation: elevation,
        latitude,
        wind_drift: drift,
        upwind_near: near,
        upwind_barrier: barrier,
        orographic_rise,
        rain_shadow,
        coast: coast_val,
        ocean: ocean_val,
        upwind_marine,
        marine_exposure: marine_exp,
        temperature,
        vapor,
        rainfall,
        soil,
        volcanic_province: volcanic,
        limestone,
        plateau: plateau_val,
        cloud_moisture,
        weights,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_shadow_drains_the_leeward_side() {
        let params = FoundationParams::default();
        let (_, _, windward) = precipitation_with(&params, 0.5, 190.0, 110.0, 110.0);
        let (_, _, plain) = precipitation_with(&params, 0.5, 110.0, 110.0, 110.0);
        let (_, _, leeward) = precipitation_with(&params, 0.5, 110.0, 150.0, 190.0);
        assert!(windward > plain && plain > leeward);
    }

    #[test]
    fn desert_and_grassland_are_separated_by_dry_country() {
        let noise = Perlin::new(42);
        let mut longest = 0;
        let mut run = 0;
        for x in -3600..=-1840 {
            let c = sample(&noise, x as f32, -8192.0, None);
            if c.weights.dominant().0 == Biome::Steppe {
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
        assert_eq!(
            weights(&noise, -3600.0, -8192.0).dominant().0,
            Biome::Desert
        );
        assert_eq!(
            weights(&noise, -1840.0, -8192.0).dominant().0,
            Biome::Plains
        );
        assert!(longest > 800, "steppe width {longest}");
    }

    #[test]
    fn weights_are_finite_normalized_across_large_windows() {
        for seed in [42, 999, 20261208] {
            let noise = Perlin::new(seed);
            for z in (-12288..12288).step_by(64) {
                for x in (-12288..12288).step_by(64) {
                    let c = sample(&noise, x as f32, z as f32, None);
                    let w = c.weights;
                    assert!(w.get(Biome::Karst) == 0.0 || c.soil < 0.49);
                    assert!(w.get(Biome::Desert) == 0.0 || w.get(Biome::Plains) == 0.0);
                    assert!((w.sum() - 1.0).abs() < 1e-5, "{w:?}");
                    for biome in Biome::ALL {
                        let value = w.get(biome);
                        assert!(
                            value.is_finite() && (0.0..=1.0).contains(&value),
                            "{biome:?} {value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn foundation_channels_expose_decomposed_intermediate_fields() {
        let noise = Perlin::new(42);
        let s = sample(&noise, 3264.0, 2400.0, None);
        for channel in FoundationChannel::CORE {
            let v = channel.extract(&s);
            assert!(
                v.is_finite(),
                "{} produced non-finite value",
                channel.name()
            );
        }
        assert!(s.cloud_moisture > 0.90);
    }
}
