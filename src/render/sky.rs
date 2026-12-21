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

mod cloud;

use glam::Vec3;

use super::shadow;
use crate::settings::Air;
use crate::world::terrain::Environment;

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

#[derive(Default)]
pub(super) struct Weather {
    pub ground: f32,
    pub fog: f32,
    pub overcast: f32,
    pub rain: f32,
    pub cloud_cover: f32,
}

pub(super) fn weather(air: Air, elapsed: f32, site: Environment) -> Weather {
    let day = elapsed / super::DAY_CYCLE_SECONDS;
    let seconds = elapsed.rem_euclid(super::DAY_CYCLE_SECONDS);
    let phase = seconds * std::f32::consts::TAU / super::DAY_CYCLE_SECONDS;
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
    let (overcast, fog) = match air {
        Air::Auto => (0.93 * rain, saturation),
        Air::Ground => (0.80, 0.0),
        Air::Clear => (0.0, 0.0),
        Air::Overcast => (0.85, 0.0),
        Air::Mist => (0.35, 0.0),
        Air::Fog => (1.0, 1.0),
        Air::Storm => (1.0, wet * 0.65),
        Air::Off => (0.0, 0.0),
    };
    let cloud_cover = cloud::coverage(air, site, phase, rain, wet, cool, winter_mist);
    Weather {
        ground,
        fog,
        overcast: overcast.max(fog),
        rain,
        cloud_cover,
    }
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
    Stop { altitude: 0.0, daylight: 0.52, sun: [1.00, 0.48, 0.16], sun_intensity: 0.92,
           ambient: [0.09, 0.16, 0.34], ambient_scale: 0.42,
           horizon: [0.72, 0.21, 0.045], zenith: [0.012, 0.095, 0.215], night: 0.00, twilight: 1.00 },
    Stop { altitude: -1.0, daylight: 0.36, sun: [0.95, 0.34, 0.12], sun_intensity: 0.00,
           ambient: [0.048, 0.09, 0.24], ambient_scale: 0.22,
           horizon: [0.46, 0.105, 0.028], zenith: [0.010, 0.062, 0.185], night: 0.00, twilight: 0.82 },
    Stop { altitude: -6.0, daylight: 0.12, sun: [0.85, 0.28, 0.12], sun_intensity: 0.00,
           ambient: [0.014, 0.032, 0.085], ambient_scale: 0.10,
           horizon: [0.22, 0.050, 0.028], zenith: [0.005, 0.025, 0.085], night: 0.08, twilight: 0.34 },
    Stop { altitude: -12.0, daylight: 0.035, sun: [0.30, 0.20, 0.30], sun_intensity: 0.00,
           ambient: [0.007, 0.016, 0.047], ambient_scale: 0.045,
           horizon: [0.022, 0.040, 0.11], zenith: [0.002, 0.009, 0.034], night: 0.58, twilight: 0.08 },
    Stop { altitude: -18.0, daylight: 0.008, sun: [0.10, 0.10, 0.16], sun_intensity: 0.00,
           ambient: [0.004, 0.009, 0.026], ambient_scale: 0.02,
           horizon: [0.005, 0.011, 0.035], zenith: [0.0008, 0.003, 0.014], night: 0.98, twilight: 0.00 },
    Stop { altitude: -40.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.003, 0.007, 0.022], ambient_scale: 0.02,
           horizon: [0.004, 0.009, 0.030], zenith: [0.0006, 0.0025, 0.012], night: 1.00, twilight: 0.00 },
    Stop { altitude: -90.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.003, 0.007, 0.022], ambient_scale: 0.02,
           horizon: [0.004, 0.009, 0.030], zenith: [0.0006, 0.0025, 0.012], night: 1.00, twilight: 0.00 },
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
        let midday = DAY_CYCLE_SECONDS * 0.25;
        assert_eq!(weather(Air::Auto, 0.0, site).ground, 0.0);
        assert_eq!(weather(Air::Ground, 0.0, site).ground, 0.0);
        assert!(weather(Air::Auto, winter, site).ground > 0.99);
        // 旧版 30 分钟一天中的 90 秒，在真实 24 小时一天中对应 72 分钟。
        assert_eq!(weather(Air::Auto, winter + 4_320.0, site).ground, 0.0);
        let rain = Environment { front: 0.6, ..site };
        assert!(weather(Air::Auto, midday, rain).ground > 0.99);
        let dry = Environment { humidity: 0.2, ..rain };
        assert_eq!(weather(Air::Storm, midday, dry).ground, 0.0);
        assert_eq!(weather(Air::Storm, midday, dry).fog, 0.0);
        assert_eq!(weather(Air::Mist, midday, site).fog, 0.0);
        let saturated = Environment { humidity: 0.95, front: 0.0, ..site };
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
        assert_eq!(clear.horizon_fade, 0.0, "晴好天气只着色远处物体，不羽化轮廓");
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
