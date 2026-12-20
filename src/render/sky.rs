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

/// 一层方块云：基准海拔、成片覆盖率与整层高度跨度（方块）；中层跨度内包含各云类的云底与云顶。
/// 高度从低到高固定为层云、积云、卷云；覆盖率为 0 表示这一层不存在。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CloudDeck {
    pub base: f32,
    pub coverage: f32,
    pub thickness: f32,
}

impl CloudDeck {
    pub fn packed(self) -> [f32; 4] {
        [self.base, self.coverage, self.thickness, 0.0]
    }
}

#[derive(Default)]
pub(super) struct Weather {
    pub ground: f32,
    pub fog: f32,
    pub overcast: f32,
    pub rain: f32,
    /// 低、中、高三层。自然条件下最多两层同时存在，且各自有独立云底和厚度。
    pub clouds: [CloudDeck; 3],
    /// 局地中层云谱：水汽、对流潜势、碎云倾向、平缓层状云倾向，均归一化到 0..1。
    pub cloud_environment: [f32; 4],
}

/// 三层方块云的基准高度和高度跨度（方块）。中层在 720～1080 米间按云类决定云底与云顶。
const CLOUD_DECKS: [(f32, f32); 3] = [(540.0, 30.0), (720.0, 360.0), (1120.0, 10.0)];

/// 中层云统一高度带，供着色器与 CPU 云场模型共用。
pub(super) const MID_CLOUD_BASE: f32 = 720.0;
pub(super) const MID_CLOUD_BAND_LAYERS: i32 = 30;

fn deck(layer: usize, coverage: f32) -> CloudDeck {
    let (base, thickness) = CLOUD_DECKS[layer];
    CloudDeck {
        base,
        coverage: coverage.clamp(0.0, 1.0),
        thickness,
    }
}

/// 由地表水汽、温度、地形高度、季节与移动锋面决定各高度云量。
///
/// - 低层：湿冷空气、辐射雾或降水形成的层云；
/// - 中层：日间受热与水汽对流形成的积云，锋前增厚；
/// - 高层：锋面抬升形成的薄卷云，常在降水到来前出现，随后被厚低云遮蔽。
fn cloud_layers(
    air: Air,
    site: Environment,
    phase: f32,
    rain: f32,
    wet: f32,
    cool: f32,
    winter_mist: f32,
) -> [CloudDeck; 3] {
    let (low, mid, high) = match air {
        Air::Auto => {
            let calm = 1.0 - smoothstep((site.front.abs() - 0.05) / 0.42);
            let low_source = rain * 0.95
                + wet * cool * (0.52 + 0.22 * calm)
                + winter_mist * 0.30;
            let mut low_coverage = smoothstep((low_source - 0.20) / 0.52);

            // 自由大气的水汽不只来自当地土壤：把长期降雨和锋前抬升也算进对流潜势。
            // 否则干暖的晴天会被误判成永远无云，而实际常见的疏积云来自上方水汽输送。
            let moist = smoothstep(
                (site.humidity + 0.16 * site.rainfall + 0.10 - 0.15) / 0.45,
            );
            let warm = smoothstep((site.temperature_c - 1.0) / 22.0);
            let heating = smoothstep((phase.sin() + 0.10) / 0.80);
            let mid_raw = moist
                * (0.20 + 0.36 * warm * (0.48 + 0.52 * heating)
                    + 0.08 * heating
                    + 0.26 * site.front.max(0.0));
            let mut mid_coverage = smoothstep((mid_raw - 0.12) / 0.46).min(0.92);

            // 锋前冰晶云带：锋面指数从负值上升时先出现高层卷云，进入雨带后消退。
            let cirrus_band = smoothstep((site.front + 0.02) / 0.24)
                * (1.0 - smoothstep((site.front - 0.24) / 0.38));
            let mut high_coverage =
                cirrus_band * (0.16 + 0.24 * (1.0 - 0.55 * wet));

            // 厚低云遮蔽高空，降水区上空很少还能同时看到中、高两层。
            mid_coverage *= 1.0 - 0.55 * low_coverage;
            high_coverage *= (1.0 - 0.90 * low_coverage) * (1.0 - 0.65 * rain);

            // 三种高度同时达到可见覆盖率时，让最弱的一层退出，避免三层常驻。
            if low_coverage > 0.04 && mid_coverage > 0.04 && high_coverage > 0.04 {
                if low_coverage <= mid_coverage && low_coverage <= high_coverage {
                    low_coverage = 0.0;
                } else if mid_coverage <= high_coverage {
                    mid_coverage = 0.0;
                } else {
                    high_coverage = 0.0;
                }
            }
            (low_coverage, mid_coverage, high_coverage)
        }
        Air::Ground => (0.64, 0.0, 0.0),
        Air::Clear => (0.0, 0.22, 0.0),
        Air::Overcast => (0.86, 0.16, 0.0),
        Air::Mist => (0.32, 0.0, 0.0),
        Air::Fog => (0.0, 0.0, 0.0),
        Air::Storm => (0.95, 0.12, 0.0),
        Air::Off => (0.0, 0.0, 0.0),
    };
    [deck(0, low), deck(1, mid), deck(2, high)]
}

/// 把局地气候折算成中层各形态的生成权重：干热空气只能形成零碎薄云或稀疏平云，
/// 只有同时具备水汽、温暖空气和锋面抬升的环境才容易发展出高厚体积云。
fn cloud_environment(site: Environment) -> [f32; 4] {
    let moisture = smoothstep((site.humidity + 0.16 * site.rainfall + 0.10 - 0.15) / 0.45);
    let warmth = smoothstep((site.temperature_c - 1.0) / 22.0);
    let lift = smoothstep((site.front + 0.12) / 0.50);
    let rain_feed = smoothstep(site.rainfall / 0.80);
    let convection = moisture * warmth * (0.45 + 0.55 * lift) * (0.65 + 0.35 * rain_feed);
    let fragments = (1.05 - 0.45 * moisture) * (0.75 + 0.25 * (1.0 - warmth));
    let layers = 0.25 + 0.65 * moisture * (0.55 + 0.45 * (1.0 - convection));
    [
        moisture,
        convection.clamp(0.0, 1.0),
        fragments.clamp(0.0, 1.0),
        layers.clamp(0.0, 1.0),
    ]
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
    let clouds = cloud_layers(air, site, phase, rain, wet, cool, winter_mist);
    Weather {
        ground,
        fog,
        overcast: overcast.max(fog),
        rain,
        clouds,
        cloud_environment: cloud_environment(site),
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
    fn natural_cloud_samples_vary_by_climate_and_never_stack_three_layers() {
        use crate::world::{MapKind, World, terrain::TerrainConfig};
        let mut seen_low = false;
        let mut seen_mid = false;
        let mut seen_high = false;
        let mut seen_pair = false;
        for seed in [0u32, 7, 42, 99, 20261208] {
            let world = World::with_map(TerrainConfig::from_seed(seed), MapKind::Natural);
            for seconds in [0.0f32, 5_760.0, 21_600.0, 33_600.0] {
                let site = world.environment(0.0, 210.0, seconds);
                let w = weather(Air::Auto, seconds, site);
                let active: Vec<bool> = w
                    .clouds
                    .iter()
                    .map(|deck| deck.coverage > 0.02)
                    .collect();
                let count = active.iter().filter(|&&on| on).count();
                assert!(count <= 2, "seed {seed} t {seconds}: {active:?}");
                seen_low |= active[0];
                seen_mid |= active[1];
                seen_high |= active[2];
                seen_pair |= count == 2;
                if seed == 42 && seconds == 21_600.0 {
                    assert!(active[1] && !active[0] && !active[2], "温带疏积云: {active:?}");
                }
                if seed == 0 && seconds == 0.0 {
                    assert!(active[2] && !active[0] && !active[1], "干热锋前卷云: {active:?}");
                }
            }
        }
        assert!(seen_low && seen_mid && seen_high && seen_pair);
    }

    #[test]
    fn local_climate_limits_towering_clouds_in_dry_air_but_not_in_moist_temperate_air() {
        let desert = Environment {
            temperature_c: 32.0,
            humidity: 0.12,
            rainfall: 0.10,
            front: -0.25,
            elevation: 420.0,
        };
        let temperate = Environment {
            temperature_c: 18.0,
            humidity: 0.90,
            rainfall: 0.85,
            front: 0.20,
            elevation: 30.0,
        };
        let dry = cloud_environment(desert);
        let moist = cloud_environment(temperate);
        assert!(dry.iter().chain(&moist).all(|value| (0.0..=1.0).contains(value)));
        assert!(dry[1] < 0.05, "dry convection: {dry:?}");
        assert!(moist[1] > dry[1] * 12.0, "dry {dry:?}, moist {moist:?}");
        assert!(dry[2] > moist[2], "dry air should favor fragments: {dry:?} vs {moist:?}");
        assert!(dry[3] < moist[3], "moist air should favor even layers: {dry:?} vs {moist:?}");
    }

    #[test]
    fn natural_map_desert_core_has_less_convection_than_temperate_spawn() {
        use crate::world::{MapKind, World, terrain::TerrainConfig};
        let world = World::with_map(TerrainConfig::from_seed(42), MapKind::Natural);
        let desert_site = world.environment(-5760.0, -8192.0, 21_600.0);
        let spawn_site = world.environment(0.0, 0.0, 21_600.0);
        let desert = cloud_environment(desert_site);
        let spawn = cloud_environment(spawn_site);
        assert!(desert[1] < 0.15, "desert profile {desert:?}");
        assert!(desert[1] < spawn[1] * 0.5, "desert {desert:?}, spawn {spawn:?}");
        assert!(desert[2] > spawn[2], "desert {desert:?}, spawn {spawn:?}");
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
