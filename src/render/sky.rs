//! 太阳高度角驱动的天空与光照调色板。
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

/// 以地表对比度降至约 2% 的距离统一控制散射和远景预算。
pub(super) fn visibility(air: Air, seconds: f32) -> f32 {
    match air {
        Air::Auto => {
            let phase = seconds * std::f32::consts::TAU / super::DAY_CYCLE_SECONDS;
            let morning = smoothstep(phase.cos());
            let dusk = smoothstep(-phase.cos());
            let night = smoothstep(-phase.sin());
            4.0 / (0.00032 - 0.00018 * morning + 0.0012 * dusk + 0.00015 * night)
        }
        Air::Clear => 32000.0,
        Air::Overcast => 6500.0,
        Air::Mist => 2050.0,
        Air::Ground => 18000.0,
        Air::Fog => 768.0,
        Air::Storm => 256.0,
        Air::Off => f32::INFINITY,
    }
}

#[derive(Default)]
pub(super) struct Weather {
    pub ground: f32,
    pub fog: f32,
    pub coverage: f32,
    pub overcast: f32,
    pub dusk: f32,
    pub rain: f32,
}

pub(super) fn weather(air: Air, elapsed: f32, site: Environment) -> Weather {
    let day = elapsed / super::DAY_CYCLE_SECONDS;
    let seconds = elapsed.rem_euclid(super::DAY_CYCLE_SECONDS);
    let phase = seconds * std::f32::consts::TAU / super::DAY_CYCLE_SECONDS;
    let dusk = smoothstep(0.5 - 0.5 * phase.cos());
    // 一年 32 个游戏日，从春季开始。冬晨的辐射雾只持续到日出后约一分钟。
    let winter = smoothstep((-(day * std::f32::consts::TAU / 32.0).sin() - 0.71) / 0.29);
    let dawn = smoothstep(phase.cos()) * smoothstep((phase.sin() + 0.06) / 0.06)
        * (1.0 - smoothstep(phase.sin() / 0.20));
    let cool = smoothstep((17.0 - site.temperature_c) / 12.0);
    let wet = smoothstep((site.humidity - 0.68) / 0.17);
    // 长期降雨量仅影响移动雨带的成雨门槛。
    let rain = match air {
        Air::Auto | Air::Ground => smoothstep((site.front + 0.24 * site.rainfall - 0.48) / 0.23),
        Air::Storm => 1.0,
        _ => 0.0,
    };
    let winter_mist = winter * dawn * cool * smoothstep((site.humidity - 0.35) / 0.30);
    let ground = match air {
        Air::Auto | Air::Ground | Air::Storm => (wet * rain).max(winter_mist),
        _ => 0.0,
    };
    // 可视距离控制空气消光。饱和雾另外要求湿冷和低风速，或显式预览浓雾。
    let still = 1.0 - smoothstep(site.front.abs() / 0.15);
    let saturation = wet * cool * still * smoothstep((site.humidity - 0.81) / 0.10);
    let (coverage, overcast, fog) = match air {
        Air::Auto => (-0.045 + 0.30 * rain, 0.93 * rain, saturation),
        Air::Ground => (0.15, 0.80, 0.0),
        Air::Clear => (-0.16, 0.0, 0.0),
        Air::Overcast => (0.17, 0.85, 0.0),
        Air::Mist => (0.0, 0.35, 0.0),
        Air::Fog => (0.30, 1.0, 1.0),
        Air::Storm => (0.30, 1.0, wet * 0.65),
        Air::Off => (-0.045, 0.0, 0.0),
    };
    Weather { ground, coverage, overcast: overcast.max(fog), dusk, fog, rain }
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
    /// 综合日照强度 0..1（云层、太阳光晕和旧参数共用）。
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

/// 关键帧按高度角从高到低排列；采样时在相邻两帧之间平滑插值。
#[derive(Clone, Copy)]
struct Stop {
    altitude: f32,
    daylight: f32,
    sun: [f32; 3],
    sun_intensity: f32,
    ambient: [f32; 3],
    ambient_scale: f32,
    horizon: [f32; 3],
    zenith: [f32; 3],
    night: f32,
    twilight: f32,
}

#[rustfmt::skip]
const STOPS: [Stop; 10] = [
    Stop { altitude: 90.0, daylight: 1.00, sun: [1.00, 0.88, 0.71], sun_intensity: 1.18,
           ambient: [0.34, 0.45, 0.63], ambient_scale: 1.00,
           horizon: [0.34, 0.62, 0.88], zenith: [0.035, 0.20, 0.62], night: 0.00, twilight: 0.00 },
    Stop { altitude: 20.0, daylight: 1.00, sun: [1.00, 0.80, 0.56], sun_intensity: 1.12,
           ambient: [0.35, 0.46, 0.64], ambient_scale: 1.00,
           horizon: [0.36, 0.62, 0.86], zenith: [0.035, 0.20, 0.62], night: 0.00, twilight: 0.00 },
    Stop { altitude: 6.0, daylight: 0.90, sun: [1.00, 0.66, 0.36], sun_intensity: 0.95,
           ambient: [0.34, 0.39, 0.57], ambient_scale: 0.85,
           horizon: [0.52, 0.60, 0.78], zenith: [0.06, 0.18, 0.50], night: 0.00, twilight: 0.35 },
    Stop { altitude: 0.0, daylight: 0.55, sun: [1.00, 0.45, 0.18], sun_intensity: 0.75,
           ambient: [0.25, 0.26, 0.39], ambient_scale: 0.55,
           horizon: [0.95, 0.40, 0.16], zenith: [0.10, 0.12, 0.30], night: 0.00, twilight: 1.00 },
    Stop { altitude: -1.0, daylight: 0.42, sun: [0.95, 0.32, 0.12], sun_intensity: 0.00,
           ambient: [0.19, 0.20, 0.32], ambient_scale: 0.35,
           horizon: [0.62, 0.26, 0.16], zenith: [0.07, 0.09, 0.22], night: 0.00, twilight: 0.85 },
    Stop { altitude: -6.0, daylight: 0.16, sun: [0.85, 0.28, 0.12], sun_intensity: 0.00,
           ambient: [0.040, 0.048, 0.085], ambient_scale: 0.12,
           horizon: [0.12, 0.13, 0.24], zenith: [0.020, 0.035, 0.10], night: 0.05, twilight: 0.45 },
    Stop { altitude: -12.0, daylight: 0.05, sun: [0.30, 0.20, 0.30], sun_intensity: 0.00,
           ambient: [0.020, 0.026, 0.055], ambient_scale: 0.06,
           horizon: [0.045, 0.055, 0.13], zenith: [0.006, 0.012, 0.045], night: 0.45, twilight: 0.10 },
    Stop { altitude: -18.0, daylight: 0.012, sun: [0.10, 0.10, 0.16], sun_intensity: 0.00,
           ambient: [0.014, 0.020, 0.050], ambient_scale: 0.03,
           horizon: [0.016, 0.024, 0.070], zenith: [0.002, 0.006, 0.026], night: 0.95, twilight: 0.00 },
    Stop { altitude: -40.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.012, 0.018, 0.045], ambient_scale: 0.02,
           horizon: [0.012, 0.020, 0.060], zenith: [0.002, 0.006, 0.028], night: 1.00, twilight: 0.00 },
    Stop { altitude: -90.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.012, 0.018, 0.045], ambient_scale: 0.02,
           horizon: [0.012, 0.020, 0.060], zenith: [0.002, 0.006, 0.028], night: 1.00, twilight: 0.00 },
];

fn sample(altitude_deg: f32) -> Stop {
    if altitude_deg >= STOPS[0].altitude {
        return STOPS[0];
    }
    for pair in STOPS.windows(2) {
        let (high, low) = (pair[0], pair[1]);
        if altitude_deg >= low.altitude {
            let t = (altitude_deg - low.altitude) / (high.altitude - low.altitude);
            return low.mix(high, smoothstep(t));
        }
    }
    STOPS[STOPS.len() - 1]
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl Stop {
    fn mix(self, other: Self, t: f32) -> Self {
        let fade = |a: f32, b: f32| a + (b - a) * t;
        Self {
            altitude: fade(self.altitude, other.altitude),
            daylight: fade(self.daylight, other.daylight),
            sun: mix3(self.sun, other.sun, t),
            sun_intensity: fade(self.sun_intensity, other.sun_intensity),
            ambient: mix3(self.ambient, other.ambient, t),
            ambient_scale: fade(self.ambient_scale, other.ambient_scale),
            horizon: mix3(self.horizon, other.horizon, t),
            zenith: mix3(self.zenith, other.zenith, t),
            night: fade(self.night, other.night),
            twilight: fade(self.twilight, other.twilight),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::clock::DAY_CYCLE_SECONDS;

    #[test]
    fn zero_seconds_is_sunrise_and_the_preview_stays_in_daylight() {
        let sunrise = Atmosphere::from_time(0.0);
        assert!(sunrise.altitude_deg.abs() < 0.01);
        assert_eq!(sunrise.phase, Phase::Golden);
        let preview = Atmosphere::from_time(crate::render::clock::PREVIEW_TIME_SECONDS);
        assert_eq!(preview.phase, Phase::Day);
        assert!(preview.altitude_deg > 40.0);
    }

    #[test]
    fn valley_fog_requires_wet_rain_or_a_cold_winter_dawn() {
        let site = Environment { temperature_c: 3.0, humidity: 0.90, rainfall: 0.9, front: -0.2, elevation: 105.0 };
        let winter = 24.0 * DAY_CYCLE_SECONDS;
        assert_eq!(weather(Air::Auto, 0.0, site).ground, 0.0);
        assert_eq!(weather(Air::Ground, 0.0, site).ground, 0.0);
        assert!(weather(Air::Auto, winter, site).ground > 0.99);
        assert_eq!(weather(Air::Auto, winter + 90.0, site).ground, 0.0);
        let rain = Environment { front: 0.6, ..site };
        assert!(weather(Air::Auto, 450.0, rain).ground > 0.99);
        let dry = Environment { humidity: 0.2, ..rain };
        assert_eq!(weather(Air::Storm, 450.0, dry).ground, 0.0);
        assert_eq!(weather(Air::Storm, 450.0, dry).fog, 0.0);
        assert_eq!(weather(Air::Mist, 450.0, site).fog, 0.0);
        let saturated = Environment { humidity: 0.95, front: 0.0, ..site };
        assert!(weather(Air::Auto, 0.0, saturated).fog > 0.99);
        assert!(visibility(Air::Mist, 0.0) > visibility(Air::Fog, 0.0));
        assert!(visibility(Air::Ground, 0.0) > visibility(Air::Mist, 0.0));
    }

    #[test]
    fn visibility_follows_time_and_weather() {
        let at = |phase| visibility(Air::Auto, DAY_CYCLE_SECONDS * phase);
        assert!(at(0.0) > at(0.25) && at(0.25) > at(0.5));
        assert!((at(0.0) - at(1.0)).abs() < 1.0);
        assert!(visibility(Air::Clear, 0.0) > at(0.0));
        assert!(at(0.5) > visibility(Air::Fog, 0.0));
        assert!(visibility(Air::Fog, 0.0) > visibility(Air::Storm, 0.0));
        assert_eq!(4.0 / visibility(Air::Off, 0.0), 0.0);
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
        let noon = Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(90.0, true)));
        assert!(noon.daylight > 0.99 && noon.sun_intensity > 0.99);
        let horizon = Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(0.0, false)));
        assert!(horizon.sun_intensity > 0.0);
        assert!(horizon.twilight > 0.9);
        let below = Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(-1.0, true)));
        assert!(below.sun_intensity < 0.01);
        let midnight = Atmosphere::from_sun(shadow::sun_direction(shadow::time_at_elevation(-90.0, true)));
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
