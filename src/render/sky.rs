//! 太阳高度角驱动的天空与光照调色板。
//!
//! 季节、锋面、雾与分层云潜势等气象演化统一由底层 [`nature_core::dynamic`] 负责；
//! 本模块只负责把动态环境结果与太阳高度角映射为线性光学参数。
//!
//! 分档参照天文曙暮光（太阳中心高度角）：
//!
//! | 高度角 | 阶段 | 画面 |
//! | --- | --- | --- |
//! | > +6° | 白昼 | 正常日照，阴影短 |
//! | +6°..0° | 黄金时刻 | 暖色低角度阳光，阴影拉长 |
//! | 0°..-6° | 民用曙暮光 | 天空仍亮，地平线橙红 |
//! | -6°..-12° | 航海曙暮光 | 蓝调时刻，地面明显变暗 |
//! | -12°..-18° | 天文曙暮光 | 只剩深蓝余光 |
//! | < -18° | 夜晚 | 月光与星空 |
//!
//! 阶段边界只是一组关键帧的采样位置：颜色、光强都在相邻关键帧之间用 smoothstep
//! 插值，所以不会出现硬切换。清晨和黄昏共用同一套色板，区别只在高度角增减方向。

use glam::Vec3;

use super::shadow;
use crate::settings::Air;
use crate::world::terrain::Environment;
use lighting_core::daylight::sample;

/// 远景大气透视只由天气类型决定，不读取时刻、玩家位置、海拔或局地气候。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AerialPerspective {
    /// 对比度衰减到约 2% 的距离尺度（方块）。
    pub(crate) visibility: f32,
    /// 仅在恶劣天气中启用的地平线遮盖权重 0..1；晴好天气不软化物体轮廓。
    pub(crate) horizon_fade: f32,
    /// 融入雾色的权重；晴天为 0，只保留空气色的渐远着色。
    pub(crate) coverage: f32,
}

pub(super) fn aerial_perspective(air: Air) -> Option<AerialPerspective> {
    let params = |visibility, horizon_fade, coverage| {
        Some(AerialPerspective {
            visibility,
            horizon_fade,
            coverage,
        })
    };
    match air {
        // 晴好天气只有远距离着色：可见度很高，且永远不把轮廓羽化到完全消失。
        Air::Auto | Air::Clear => params(80_000.0, 0.0, 0.0),
        Air::Overcast => params(20_000.0, 0.15, 0.0),
        Air::Ground => params(14_000.0, 0.35, 0.0),
        Air::Mist => params(6_000.0, 0.80, 0.0),
        Air::Fog => params(800.0, 1.0, 1.0),
        Air::Storm => params(350.0, 1.0, 0.80),
        Air::Off => None,
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Weather {
    pub ground: f32,
    pub fog: f32,
    pub overcast: f32,
    pub rain: f32,
    pub cloud_cover: f32,
    #[allow(dead_code)]
    pub low_stratus: f32,
    #[allow(dead_code)]
    pub mid_cumulus: f32,
    #[allow(dead_code)]
    pub high_cirrus: f32,
}

pub(super) fn weather_with(
    params: &nature_core::DynamicParams,
    air: Air,
    elapsed: f32,
    site: Environment,
) -> Weather {
    let sample = nature_core::dynamic::evaluate_with(
        params,
        &nature_core::DynamicOverride::default(),
        air.to_nature_mode(),
        elapsed,
        site,
    );
    Weather {
        ground: sample.ground,
        fog: sample.fog,
        overcast: sample.overcast,
        rain: sample.rain,
        cloud_cover: sample.cloud_cover,
        low_stratus: sample.low_stratus,
        mid_cumulus: sample.mid_cumulus,
        high_cirrus: sample.high_cirrus,
    }
}

#[cfg(test)]
pub(super) fn weather(air: Air, elapsed: f32, site: Environment) -> Weather {
    weather_with(&nature_core::DynamicParams::default(), air, elapsed, site)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Day,
    Golden,
    Civil,
    Blue,
    Deep,
    Night,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "DAY",
            Self::Golden => "GOLDEN HOUR",
            Self::Civil => "CIVIL TWILIGHT",
            Self::Blue => "BLUE HOUR",
            Self::Deep => "DEEP TWILIGHT",
            Self::Night => "NIGHT",
        }
    }

    fn classify(altitude_deg: f32) -> Self {
        if altitude_deg >= 6.0 {
            Self::Day
        } else if altitude_deg >= 0.0 {
            Self::Golden
        } else if altitude_deg >= -6.0 {
            Self::Civil
        } else if altitude_deg >= -12.0 {
            Self::Blue
        } else if altitude_deg >= -18.0 {
            Self::Deep
        } else {
            Self::Night
        }
    }
}

/// 一帧的天空与光照结果，全部是线性空间的颜色。
#[derive(Clone, Copy)]
pub struct Atmosphere {
    pub altitude_deg: f32,
    pub phase: Phase,
    /// 综合日照强度 0..1。
    pub daylight: f32,
    pub sun_color: Vec3,
    /// 直射光强度；太阳落到地平线下为 0。
    pub sun_intensity: f32,
    /// 天空环境光颜色；已包含亮度，直接加到材质上。
    pub ambient: Vec3,
    /// 地面反弹光的相对强度（0..1），与环境光颜色相乘使用。
    pub ambient_scale: f32,
    pub horizon: Vec3,
    pub zenith: Vec3,
    /// 星空可见度 0..1。
    pub night: f32,
    /// 地平线附近的暖色霞光强度 0..1。
    pub twilight: f32,
}

impl Atmosphere {
    pub fn from_time(time_seconds: f32) -> Self {
        Self::from_sun(shadow::sun_direction(time_seconds))
    }

    pub fn from_sun(sun: Vec3) -> Self {
        let altitude_deg = sun.y.clamp(-1.0, 1.0).asin().to_degrees();
        let stop = sample(altitude_deg);
        Self {
            altitude_deg,
            phase: Phase::classify(altitude_deg),
            daylight: stop.daylight,
            sun_color: Vec3::from(stop.sun),
            sun_intensity: stop.sun_intensity,
            ambient: Vec3::from(stop.ambient),
            ambient_scale: stop.ambient_scale,
            horizon: Vec3::from(stop.horizon),
            zenith: Vec3::from(stop.zenith),
            night: stop.night,
            twilight: stop.twilight,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::clock::DAY_CYCLE_SECONDS;

    #[test]
    fn zero_seconds_is_sunrise_and_the_capture_stays_in_daylight() {
        let sunrise = Atmosphere::from_time(0.0);
        assert!(sunrise.altitude_deg.abs() < 0.01);
        assert_eq!(sunrise.phase, Phase::Golden);
        let capture = Atmosphere::from_time(crate::render::clock::CAPTURE_TIME_SECONDS);
        assert_eq!(capture.phase, Phase::Day);
        assert!(capture.altitude_deg > 40.0);
    }

    #[test]
    fn valley_fog_requires_wet_rain_or_a_cold_winter_dawn() {
        let site = Environment {
            temperature_c: 3.0,
            humidity: 0.90,
            rainfall: 0.9,
            front: -0.2,
            elevation: 105.0,
        };
        let winter = 24.0 * DAY_CYCLE_SECONDS;
        let midday = DAY_CYCLE_SECONDS * 0.25;
        assert_eq!(weather(Air::Auto, 0.0, site).ground, 0.0);
        assert_eq!(weather(Air::Ground, 0.0, site).ground, 0.0);
        assert!(weather(Air::Auto, winter, site).ground > 0.99);
        // 旧版 30 分钟一天中的 90 秒，在真实 24 小时一天中对应 72 分钟。
        assert_eq!(weather(Air::Auto, winter + 4_320.0, site).ground, 0.0);
        let rain = Environment { front: 0.6, ..site };
        assert!(weather(Air::Auto, midday, rain).ground > 0.99);
        let dry = Environment {
            humidity: 0.2,
            ..rain
        };
        assert_eq!(weather(Air::Storm, midday, dry).ground, 0.0);
        assert_eq!(weather(Air::Storm, midday, dry).fog, 0.0);
        assert_eq!(weather(Air::Mist, midday, site).fog, 0.0);
        let saturated = Environment {
            humidity: 0.95,
            front: 0.0,
            ..site
        };
        assert!(weather(Air::Auto, 0.0, saturated).fog > 0.99);
        let clear = aerial_perspective(Air::Clear).unwrap();
        let ground = aerial_perspective(Air::Ground).unwrap();
        let mist = aerial_perspective(Air::Mist).unwrap();
        let fog = aerial_perspective(Air::Fog).unwrap();
        assert!(clear.visibility > ground.visibility);
        assert!(ground.visibility > mist.visibility);
        assert!(mist.visibility > fog.visibility);
    }

    #[test]
    fn aerial_perspective_separates_far_tint_from_weather_blur() {
        let clear = aerial_perspective(Air::Clear).unwrap();
        let auto = aerial_perspective(Air::Auto).unwrap();
        let overcast = aerial_perspective(Air::Overcast).unwrap();
        let mist = aerial_perspective(Air::Mist).unwrap();
        let fog = aerial_perspective(Air::Fog).unwrap();
        let storm = aerial_perspective(Air::Storm).unwrap();

        assert_eq!(clear, auto);
        assert!(clear.visibility.is_finite());
        assert_eq!(
            clear.horizon_fade, 0.0,
            "晴好天气只着色远处物体，不羽化轮廓"
        );
        assert!(clear.visibility > overcast.visibility);
        assert!(overcast.visibility > mist.visibility);
        assert!(mist.visibility > fog.visibility);
        assert!(fog.visibility > storm.visibility);
        assert_eq!(storm.horizon_fade, 1.0);
        assert!(storm.coverage > overcast.coverage);
        assert!(aerial_perspective(Air::Off).is_none());
    }

    #[test]
    fn phases_follow_the_astronomical_boundaries() {
        assert_eq!(Phase::classify(31.0), Phase::Day);
        assert_eq!(Phase::classify(6.0), Phase::Day);
        assert_eq!(Phase::classify(5.9), Phase::Golden);
        assert_eq!(Phase::classify(0.0), Phase::Golden);
        assert_eq!(Phase::classify(-0.1), Phase::Civil);
        assert_eq!(Phase::classify(-6.0), Phase::Civil);
        assert_eq!(Phase::classify(-6.1), Phase::Blue);
        assert_eq!(Phase::classify(-12.1), Phase::Deep);
        assert_eq!(Phase::classify(-18.1), Phase::Night);
    }

    #[test]
    fn daylight_and_direct_sun_vanish_below_the_horizon() {
        let noon =
            Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(90.0, true)));
        assert!(noon.daylight > 0.99 && noon.sun_intensity > 0.99);
        let horizon =
            Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(0.0, false)));
        assert!(horizon.sun_intensity > 0.0);
        assert!(horizon.twilight > 0.9);
        let below =
            Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(-1.0, true)));
        assert!(below.sun_intensity < 0.01);
        let midnight = Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(
            -90.0, true,
        )));
        assert_eq!(midnight.daylight, 0.0);
        assert!(midnight.night > 0.99);
    }

    #[test]
    fn the_whole_cycle_stays_continuous() {
        let samples = 8000;
        let mut previous = Atmosphere::from_time(0.0);
        for step in 1..=samples {
            let current = Atmosphere::from_time(DAY_CYCLE_SECONDS * step as f32 / samples as f32);
            assert!(
                (current.daylight - previous.daylight).abs() < 0.02,
                "daylight jumped at {step}"
            );
            assert!(
                (current.horizon - previous.horizon).length() < 0.05,
                "horizon jumped at {step}"
            );
            assert!(
                (current.sun_color - previous.sun_color).length() < 0.05,
                "sun color jumped at {step}"
            );
            assert!(
                (current.ambient - previous.ambient).length() < 0.05,
                "ambient jumped at {step}"
            );
            previous = current;
        }
    }
}
