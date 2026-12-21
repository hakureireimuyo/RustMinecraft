//! 天气模型与天空盒之间的纯计算边界。只输出全景覆盖率，云体形态由着色器决定。

use super::smoothstep;
use crate::settings::Air;
use crate::world::terrain::Environment;

/// 低、中、高是三种天气贡献，最终都作用于同一张全景。
///
/// - 低层：湿冷空气、辐射雾或降水形成的层云；
/// - 中层：日间受热与水汽对流形成的积云，锋前增厚；
/// - 高层：锋面抬升形成的薄卷云，常在降水到来前出现，随后被厚低云遮蔽。
pub(super) fn coverage(
    air: Air,
    site: Environment,
    phase: f32,
    rain: f32,
    wet: f32,
    cool: f32,
    winter_mist: f32,
) -> f32 {
    match air {
        Air::Auto => {}
        Air::Ground => return 0.64,
        Air::Clear => return 0.22,
        Air::Overcast => return 0.86,
        Air::Mist => return 0.32,
        Air::Storm => return 0.95,
        Air::Fog | Air::Off => return 0.0,
    }

    let calm = 1.0 - smoothstep((site.front.abs() - 0.05) / 0.42);
    let low_source = rain * 0.95 + wet * cool * (0.52 + 0.22 * calm) + winter_mist * 0.30;
    let low_coverage = smoothstep((low_source - 0.20) / 0.52);

    // 自由大气的水汽不只来自当地土壤：把长期降雨和锋前抬升也算进对流潜势。
    // 否则干暖的晴天会被误判成永远无云，而实际常见的疏积云来自上方水汽输送。
    let moist = smoothstep((site.humidity + 0.16 * site.rainfall + 0.10 - 0.15) / 0.45);
    let warm = smoothstep((site.temperature_c - 1.0) / 22.0);
    let heating = smoothstep((phase.sin() + 0.10) / 0.80);
    let mid_raw = moist
        * (0.20
            + 0.36 * warm * (0.48 + 0.52 * heating)
            + 0.08 * heating
            + 0.26 * site.front.max(0.0));
    let mut mid_coverage = smoothstep((mid_raw - 0.12) / 0.46).min(0.92);

    // 锋前冰晶云带：锋面指数从负值上升时先出现高层卷云，进入雨带后消退。
    let cirrus_band =
        smoothstep((site.front + 0.02) / 0.24) * (1.0 - smoothstep((site.front - 0.24) / 0.38));
    let mut high_coverage = cirrus_band * (0.16 + 0.24 * (1.0 - 0.55 * wet));

    // 厚低云遮蔽高空，降水区上空很少还能同时看到中、高两层。
    mid_coverage *= 1.0 - 0.55 * low_coverage;
    high_coverage *= (1.0 - 0.90 * low_coverage) * (1.0 - 0.65 * rain);

    // 全景取最强贡献，薄卷云权重较低。无需为不可见的弱层构造几何数据。
    low_coverage.max(mid_coverage).max(high_coverage * 0.82)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::sky::weather;

    #[test]
    fn presets_drive_one_panorama_without_changing_the_weather_model() {
        for (air, expected) in [
            (Air::Clear, 0.22),
            (Air::Overcast, 0.86),
            (Air::Ground, 0.64),
            (Air::Mist, 0.32),
            (Air::Storm, 0.95),
            (Air::Fog, 0.0),
            (Air::Off, 0.0),
        ] {
            assert_eq!(
                weather(air, 0.0, Environment::default()).cloud_cover,
                expected
            );
        }
    }

    #[test]
    fn natural_cover_responds_to_humidity_and_sunlight() {
        let dry = Environment {
            temperature_c: 25.0,
            humidity: 0.0,
            rainfall: 0.0,
            front: -0.25,
            elevation: 30.0,
        };
        let moist = Environment {
            humidity: 0.90,
            ..dry
        };
        let cover = |time, site| weather(Air::Auto, time, site).cloud_cover;
        assert_eq!(cover(21_600.0, dry), 0.0);
        assert!(cover(21_600.0, moist) > cover(64_800.0, moist));
    }
}
