//! 限定空间动态环境演化系统。
//!
//! 统一承载原本分散在地形库与天空渲染模块中的大气动力学：
//! 1. 下垫面边界（海拔、长期水热与火山热源）与移动锋面合成局地状态 [`EnvironmentSite`]；
//! 2. 结合累计时间（昼夜循环 + 季节相位）、[`DynamicParams`]、[`DynamicOverride`] 与 [`AirMode`]，
//!    求值实时降水、冬晨辐射雾、静风饱和雾、阴天度，以及**分层保留**的低层层云、中层积云与高层卷云潜势（[`DynamicSample`]）。

use crate::foundation::{Biome, FoundationSample};
use crate::noise::Perlin;
use crate::smoothstep01;

pub const DAY_CYCLE_SECONDS: f32 = 86_400.0;
pub const YEAR_DAYS: f32 = 32.0;

/// 天气驱动模式（对应游戏设置中的大气预设，但不依赖序列化框架）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AirMode {
    #[default]
    Auto,
    Clear,
    Overcast,
    Mist,
    Ground,
    Fog,
    Storm,
    Off,
}

impl AirMode {
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Clear,
        Self::Overcast,
        Self::Mist,
        Self::Ground,
        Self::Fog,
        Self::Storm,
        Self::Off,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Clear => "clear",
            Self::Overcast => "overcast",
            Self::Mist => "mist",
            Self::Ground => "ground",
            Self::Fog => "fog",
            Self::Storm => "storm",
            Self::Off => "off",
        }
    }
}

/// 火山地表附加地热等级（与具体方块 ID 解耦）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolcanicHeat {
    #[default]
    None,
    Obsidian,
    SolidMagma,
}

/// 地表局地环境快照（连接下垫面与动态天气演化的中间物理状态）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnvironmentSite {
    pub elevation: f32,
    pub temperature_c: f32,
    pub humidity: f32,
    pub rainfall: f32,
    pub front: f32,
}

/// 动态环境演化的可调物理参数表。
///
/// `Default` 与原有运行时参数完全一致。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicParams {
    pub day_cycle_seconds: f32,
    pub year_days: f32,
    pub front_scale_x: f32,
    pub front_scale_z: f32,
    /// 锋面漂移一格所需的游戏秒数（24 小时昼夜制下默认 11,520 秒）。
    pub front_drift_seconds: f32,
    pub high_elevation_lapse_c: f32,
    pub rain_front_threshold: f32,
    pub rain_front_width: f32,
    pub rain_climate_gain: f32,
    pub calm_front_width: f32,
    pub saturation_humidity_floor: f32,
    pub high_cirrus_panorama_weight: f32,
}

impl Default for DynamicParams {
    fn default() -> Self {
        Self {
            day_cycle_seconds: DAY_CYCLE_SECONDS,
            year_days: YEAR_DAYS,
            front_scale_x: 2800.0,
            front_scale_z: 3300.0,
            front_drift_seconds: 11_520.0,
            high_elevation_lapse_c: 0.018,
            rain_front_threshold: 0.48,
            rain_front_width: 0.23,
            rain_climate_gain: 0.24,
            calm_front_width: 0.15,
            saturation_humidity_floor: 0.81,
            high_cirrus_panorama_weight: 0.82,
        }
    }
}

/// 面向观测工位或运行时干预的动态环境覆盖/偏移器。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DynamicOverride {
    pub temperature_offset_c: f32,
    pub humidity_offset: f32,
    pub front_offset: f32,
    /// 显式锁定冬季因子 `0..1`，`None` 时按累计天数自然推进。
    pub winter_lock: Option<f32>,
    /// 显式锁定降雨强度 `0..1`，`None` 时按锋面与长期雨量自然求值。
    pub rain_lock: Option<f32>,
}

/// 单点单时刻的完整动态环境拆解结果。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DynamicSample {
    pub site: EnvironmentSite,
    pub day_of_year: f32,
    pub day_phase: f32,
    pub winter: f32,
    pub dawn: f32,
    pub solar_heating: f32,
    pub cool: f32,
    pub wet: f32,
    pub calm: f32,
    pub rain: f32,
    pub winter_mist: f32,
    pub ground: f32,
    pub saturation_fog: f32,
    pub fog: f32,
    pub overcast: f32,
    pub low_stratus: f32,
    pub mid_cumulus: f32,
    pub high_cirrus: f32,
    pub cloud_cover: f32,
}

/// 可独立枚举、空间成像与统计的动态环境通道。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynamicChannel {
    Elevation,
    TemperatureC,
    Humidity,
    Front,
    Winter,
    Dawn,
    SolarHeating,
    Cool,
    Wet,
    Calm,
    Rain,
    WinterMist,
    GroundFog,
    SaturationFog,
    Fog,
    Overcast,
    LowStratus,
    MidCumulus,
    HighCirrus,
    CloudCover,
}

impl DynamicChannel {
    pub const ALL: [Self; 20] = [
        Self::Elevation,
        Self::TemperatureC,
        Self::Humidity,
        Self::Front,
        Self::Winter,
        Self::Dawn,
        Self::SolarHeating,
        Self::Cool,
        Self::Wet,
        Self::Calm,
        Self::Rain,
        Self::WinterMist,
        Self::GroundFog,
        Self::SaturationFog,
        Self::Fog,
        Self::Overcast,
        Self::LowStratus,
        Self::MidCumulus,
        Self::HighCirrus,
        Self::CloudCover,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Elevation => "elevation",
            Self::TemperatureC => "temperature_c",
            Self::Humidity => "humidity",
            Self::Front => "front",
            Self::Winter => "winter",
            Self::Dawn => "dawn",
            Self::SolarHeating => "solar_heating",
            Self::Cool => "cool",
            Self::Wet => "wet",
            Self::Calm => "calm",
            Self::Rain => "rain",
            Self::WinterMist => "winter_mist",
            Self::GroundFog => "ground_fog",
            Self::SaturationFog => "saturation_fog",
            Self::Fog => "fog",
            Self::Overcast => "overcast",
            Self::LowStratus => "low_stratus",
            Self::MidCumulus => "mid_cumulus",
            Self::HighCirrus => "high_cirrus",
            Self::CloudCover => "cloud_cover",
        }
    }

    pub fn extract(self, sample: &DynamicSample) -> f32 {
        match self {
            Self::Elevation => sample.site.elevation,
            Self::TemperatureC => sample.site.temperature_c,
            Self::Humidity => sample.site.humidity,
            Self::Front => sample.site.front,
            Self::Winter => sample.winter,
            Self::Dawn => sample.dawn,
            Self::SolarHeating => sample.solar_heating,
            Self::Cool => sample.cool,
            Self::Wet => sample.wet,
            Self::Calm => sample.calm,
            Self::Rain => sample.rain,
            Self::WinterMist => sample.winter_mist,
            Self::GroundFog => sample.ground,
            Self::SaturationFog => sample.saturation_fog,
            Self::Fog => sample.fog,
            Self::Overcast => sample.overcast,
            Self::LowStratus => sample.low_stratus,
            Self::MidCumulus => sample.mid_cumulus,
            Self::HighCirrus => sample.high_cirrus,
            Self::CloudCover => sample.cloud_cover,
        }
    }
}

/// 由静态自然基底与地表高程/火山热源计算局地环境快照 [`EnvironmentSite`]。
#[allow(clippy::too_many_arguments)]
pub fn sample_site_with(
    noise: &Perlin,
    params: &DynamicParams,
    overrides: &DynamicOverride,
    foundation: &FoundationSample,
    elevation: f32,
    biome: Biome,
    volcanic_heat: VolcanicHeat,
    x: f32,
    z: f32,
    seconds: f32,
) -> EnvironmentSite {
    let mut temperature_c = 42.0 * foundation.temperature
        - 6.0
        - params.high_elevation_lapse_c * (elevation - 210.0).max(0.0);
    let mut humidity = 0.65 * foundation.soil + 0.35 * foundation.rainfall;
    if biome == Biome::Volcanic {
        let heat = match volcanic_heat {
            VolcanicHeat::SolidMagma => 28.0,
            VolcanicHeat::Obsidian => 12.0,
            VolcanicHeat::None => 0.0,
        };
        temperature_c = 42.0 + 0.021 * elevation + heat;
        humidity *= 0.18;
    }
    temperature_c += overrides.temperature_offset_c;
    humidity = (humidity + overrides.humidity_offset).clamp(0.0, 1.0);
    let front = noise.get(
        x / params.front_scale_x - seconds / params.front_drift_seconds,
        z / params.front_scale_z + 14.3,
    ) + overrides.front_offset;

    EnvironmentSite {
        elevation,
        temperature_c,
        humidity,
        rainfall: foundation.rainfall,
        front,
    }
}

/// 不依赖体素地形时，直接以静态自然基底的宏观高程和主导群系合成局地环境快照。
pub fn sample_site_from_foundation(
    noise: &Perlin,
    params: &DynamicParams,
    overrides: &DynamicOverride,
    foundation: &FoundationSample,
    x: f32,
    z: f32,
    seconds: f32,
) -> EnvironmentSite {
    let (biome, _) = foundation.weights.dominant();
    sample_site_with(
        noise,
        params,
        overrides,
        foundation,
        foundation.base_elevation.max(100.0),
        biome,
        VolcanicHeat::None,
        x,
        z,
        seconds,
    )
}

/// 默认参数下由 [`EnvironmentSite`] 与累计时间求值完整动态环境。
pub fn evaluate(mode: AirMode, elapsed: f32, site: EnvironmentSite) -> DynamicSample {
    evaluate_with(
        &DynamicParams::default(),
        &DynamicOverride::default(),
        mode,
        elapsed,
        site,
    )
}

/// 按指定参数与覆盖器，由 [`EnvironmentSite`] 与累计时间求值完整动态环境。
pub fn evaluate_with(
    params: &DynamicParams,
    overrides: &DynamicOverride,
    mode: AirMode,
    elapsed: f32,
    mut site: EnvironmentSite,
) -> DynamicSample {
    site.temperature_c += overrides.temperature_offset_c;
    site.humidity = (site.humidity + overrides.humidity_offset).clamp(0.0, 1.0);
    site.front += overrides.front_offset;

    let day = elapsed / params.day_cycle_seconds;
    let day_of_year = day.rem_euclid(params.year_days);
    let seconds = elapsed.rem_euclid(params.day_cycle_seconds);
    let phase = seconds * std::f32::consts::TAU / params.day_cycle_seconds;

    let winter = overrides
        .winter_lock
        .map(|w| w.clamp(0.0, 1.0))
        .unwrap_or_else(|| {
            smoothstep01((-(day * std::f32::consts::TAU / params.year_days).sin() - 0.71) / 0.29)
        });
    let dawn = smoothstep01(phase.cos())
        * smoothstep01((phase.sin() + 0.06) / 0.06)
        * (1.0 - smoothstep01(phase.sin() / 0.20));
    let solar_heating = smoothstep01((phase.sin() + 0.10) / 0.80);
    let cool = smoothstep01((17.0 - site.temperature_c) / 12.0);
    let wet = smoothstep01((site.humidity - 0.68) / 0.17);

    let natural_rain = smoothstep01(
        (site.front + params.rain_climate_gain * site.rainfall - params.rain_front_threshold)
            / params.rain_front_width,
    );
    let rain = overrides
        .rain_lock
        .map(|r| r.clamp(0.0, 1.0))
        .unwrap_or(match mode {
            AirMode::Auto | AirMode::Ground => natural_rain,
            AirMode::Storm => 1.0,
            _ => 0.0,
        });

    let winter_mist = winter * dawn * cool * smoothstep01((site.humidity - 0.35) / 0.30);
    let ground = match mode {
        AirMode::Auto | AirMode::Ground | AirMode::Storm => (wet * rain).max(winter_mist),
        _ => 0.0,
    };

    let still = 1.0 - smoothstep01(site.front.abs() / params.calm_front_width);
    let saturation_fog = wet
        * cool
        * still
        * smoothstep01((site.humidity - params.saturation_humidity_floor) / 0.10);

    let (overcast_base, fog) = match mode {
        AirMode::Auto => (0.93 * rain, saturation_fog),
        AirMode::Ground => (0.80, 0.0),
        AirMode::Clear => (0.0, 0.0),
        AirMode::Overcast => (0.85, 0.0),
        AirMode::Mist => (0.35, 0.0),
        AirMode::Fog => (1.0, 1.0),
        AirMode::Storm => (1.0, wet * 0.65),
        AirMode::Off => (0.0, 0.0),
    };
    let overcast = overcast_base.max(fog);

    // 无论当前处于自动天气还是预设模式，都先算出三层物理云潜势供观测台查看。
    let calm_cloud = 1.0 - smoothstep01((site.front.abs() - 0.05) / 0.42);
    let low_source = rain * 0.95 + wet * cool * (0.52 + 0.22 * calm_cloud) + winter_mist * 0.30;
    let low_stratus = smoothstep01((low_source - 0.20) / 0.52);

    let moist = smoothstep01((site.humidity + 0.16 * site.rainfall + 0.10 - 0.15) / 0.45);
    let warm = smoothstep01((site.temperature_c - 1.0) / 22.0);
    let mid_raw = moist
        * (0.20
            + 0.36 * warm * (0.48 + 0.52 * solar_heating)
            + 0.08 * solar_heating
            + 0.26 * site.front.max(0.0));
    let mut mid_cumulus = smoothstep01((mid_raw - 0.12) / 0.46).min(0.92);

    let cirrus_band =
        smoothstep01((site.front + 0.02) / 0.24) * (1.0 - smoothstep01((site.front - 0.24) / 0.38));
    let mut high_cirrus = cirrus_band * (0.16 + 0.24 * (1.0 - 0.55 * wet));

    mid_cumulus *= 1.0 - 0.55 * low_stratus;
    high_cirrus *= (1.0 - 0.90 * low_stratus) * (1.0 - 0.65 * rain);

    let auto_cover = low_stratus
        .max(mid_cumulus)
        .max(high_cirrus * params.high_cirrus_panorama_weight);

    let cloud_cover = match mode {
        AirMode::Auto => auto_cover,
        AirMode::Ground => 0.64,
        AirMode::Clear => 0.22,
        AirMode::Overcast => 0.86,
        AirMode::Mist => 0.32,
        AirMode::Storm => 0.95,
        AirMode::Fog | AirMode::Off => 0.0,
    };

    DynamicSample {
        site,
        day_of_year,
        day_phase: phase,
        winter,
        dawn,
        solar_heating,
        cool,
        wet,
        calm: still,
        rain,
        winter_mist,
        ground,
        saturation_fog,
        fog,
        overcast,
        low_stratus,
        mid_cumulus,
        high_cirrus,
        cloud_cover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_drive_panorama_cover_deterministically() {
        for (mode, expected) in [
            (AirMode::Clear, 0.22),
            (AirMode::Overcast, 0.86),
            (AirMode::Ground, 0.64),
            (AirMode::Mist, 0.32),
            (AirMode::Storm, 0.95),
            (AirMode::Fog, 0.0),
            (AirMode::Off, 0.0),
        ] {
            assert_eq!(
                evaluate(mode, 0.0, EnvironmentSite::default()).cloud_cover,
                expected
            );
        }
    }

    #[test]
    fn natural_cover_separates_layered_clouds_and_responds_to_sunlight() {
        let dry = EnvironmentSite {
            temperature_c: 25.0,
            humidity: 0.0,
            rainfall: 0.0,
            front: -0.25,
            elevation: 30.0,
        };
        let moist = EnvironmentSite {
            humidity: 0.90,
            ..dry
        };
        assert_eq!(evaluate(AirMode::Auto, 21_600.0, dry).cloud_cover, 0.0);
        let noon = evaluate(AirMode::Auto, 21_600.0, moist);
        let midnight = evaluate(AirMode::Auto, 64_800.0, moist);
        assert!(noon.cloud_cover > midnight.cloud_cover);
        assert!(noon.mid_cumulus > midnight.mid_cumulus);
    }

    #[test]
    fn cirrus_leads_advancing_front_before_heavy_rain_masks_it() {
        let base = EnvironmentSite {
            elevation: 120.0,
            temperature_c: 18.0,
            humidity: 0.45,
            rainfall: 0.5,
            front: 0.12,
        };
        let ahead = evaluate(AirMode::Auto, 21_600.0, base);
        let storm_core = evaluate(
            AirMode::Auto,
            21_600.0,
            EnvironmentSite {
                humidity: 0.92,
                front: 0.85,
                ..base
            },
        );
        assert!(ahead.high_cirrus > storm_core.high_cirrus);
        assert!(storm_core.rain > ahead.rain);
        assert!(storm_core.low_stratus > ahead.low_stratus);
    }
}
