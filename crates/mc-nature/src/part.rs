//! 标准部件规格（`*.part` 版本化小端二进制）与总装插槽契约质检。
//!
//! 工厂各工位独立打磨出的自然基底部件（`MCFD v1`）与动态环境部件（`MCDY v1`）均经本模块执行契约门禁校验并落盘；
//! 游戏总装线只检查插槽契约是否合格，从而与单个部件的迭代进度解耦。

use std::fs;
use std::io::Write;
use std::path::Path;

use crate::binary::{Reader, Writer};
use crate::dynamic::{self, AirMode, DynamicOverride, DynamicParams, EnvironmentSite};
use crate::foundation::{self, Biome, FoundationParams};
use crate::noise::Perlin;

pub const FOUNDATION_PART_MAGIC: &[u8; 4] = b"MCFD";
pub const DYNAMIC_PART_MAGIC: &[u8; 4] = b"MCDY";
pub const PART_VERSION: u16 = 1;

fn fnv1a(tag: &[u8], payload: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in tag.iter().chain(payload.iter()) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn check_positive(name: &str, value: f32, min: f32, max: f32) -> Result<(), String> {
    if !value.is_finite() || value < min || value > max {
        Err(format!("参数 {name}={value} 超出合法区间 [{min}, {max}]"))
    } else {
        Ok(())
    }
}

fn check_ramp(name: &str, (lo, hi): (f32, f32), min: f32, max: f32) -> Result<(), String> {
    if !lo.is_finite() || !hi.is_finite() || lo < min || hi > max || lo >= hi {
        Err(format!(
            "渐变区间 {name}=({lo}, {hi}) 必须满足 {min} <= lo < hi <= {max}"
        ))
    } else {
        Ok(())
    }
}

impl FoundationParams {
    fn encode_fields(&self, w: &mut Writer) {
        w.f32(self.warp_scale);
        w.f32(self.warp_amp);
        w.f32(self.continent_scale);
        w.f32(self.continent_uplift_gain);
        w.f32(self.uplift_scale);
        w.f32(self.coast_scale);
        w.f32(self.moisture_scale);
        w.f32(self.province_scale);
        w.f32(self.latitude_half_period);
        w.f32(self.longitude_period);
        w.f32(self.orographic_rise_gain);
        w.f32(self.rain_shadow_loss);
        w.f32(self.latitude_cooling);
        w.f32(self.elevation_lapse_rate);
        w.f32(self.soil_temp_evaporation);
        w.f32(self.volcanic_ramp.0);
        w.f32(self.volcanic_ramp.1);
        w.f32(self.desert_edge.0);
        w.f32(self.desert_edge.1);
        w.f32(self.grass_edge.0);
        w.f32(self.grass_edge.1);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, String> {
        Ok(Self {
            warp_scale: r.f32()?,
            warp_amp: r.f32()?,
            continent_scale: r.f32()?,
            continent_uplift_gain: r.f32()?,
            uplift_scale: r.f32()?,
            coast_scale: r.f32()?,
            moisture_scale: r.f32()?,
            province_scale: r.f32()?,
            latitude_half_period: r.f32()?,
            longitude_period: r.f32()?,
            orographic_rise_gain: r.f32()?,
            rain_shadow_loss: r.f32()?,
            latitude_cooling: r.f32()?,
            elevation_lapse_rate: r.f32()?,
            soil_temp_evaporation: r.f32()?,
            volcanic_ramp: (r.f32()?, r.f32()?),
            desert_edge: (r.f32()?, r.f32()?),
            grass_edge: (r.f32()?, r.f32()?),
        })
    }

    /// 计算用于地形缓存目录隔离的稳定 64 位内容指纹。
    pub fn digest(&self) -> u64 {
        let mut w = Writer::new(84);
        self.encode_fields(&mut w);
        fnv1a(b"MC-FOUNDATION-PARAMS-V1", &w.finish())
    }

    /// 自然基底部件的总装插槽契约门禁：核验参数定义域及跨坐标采样不变量。
    pub fn validate_contract(&self) -> Result<(), String> {
        check_positive("warp_scale", self.warp_scale, 64.0, 1_000_000.0)?;
        check_positive("warp_amp", self.warp_amp, 0.0, 100_000.0)?;
        check_positive("continent_scale", self.continent_scale, 256.0, 2_000_000.0)?;
        check_positive(
            "continent_uplift_gain",
            self.continent_uplift_gain,
            0.0,
            4.0,
        )?;
        check_positive("uplift_scale", self.uplift_scale, 128.0, 1_000_000.0)?;
        check_positive("coast_scale", self.coast_scale, 64.0, 500_000.0)?;
        check_positive("moisture_scale", self.moisture_scale, 128.0, 1_000_000.0)?;
        check_positive("province_scale", self.province_scale, 128.0, 2_000_000.0)?;
        check_positive(
            "latitude_half_period",
            self.latitude_half_period,
            512.0,
            4_000_000.0,
        )?;
        check_positive(
            "longitude_period",
            self.longitude_period,
            512.0,
            4_000_000.0,
        )?;
        check_positive("orographic_rise_gain", self.orographic_rise_gain, 0.0, 4.0)?;
        check_positive("rain_shadow_loss", self.rain_shadow_loss, 0.0, 4.0)?;
        check_positive("latitude_cooling", self.latitude_cooling, 0.0, 2.0)?;
        check_positive("elevation_lapse_rate", self.elevation_lapse_rate, 0.0, 0.1)?;
        check_positive(
            "soil_temp_evaporation",
            self.soil_temp_evaporation,
            0.0,
            1.0,
        )?;
        check_ramp("volcanic_ramp", self.volcanic_ramp, -1.0, 1.0)?;
        check_ramp("desert_edge", self.desert_edge, 0.0, 1.0)?;
        check_ramp("grass_edge", self.grass_edge, 0.0, 1.0)?;
        if self.desert_edge.1 > self.grass_edge.0 {
            return Err(format!(
                "desert_edge.1 ({}) 不能超过 grass_edge.0 ({})，必须保留半干旱过渡带且防止荒漠与平原权重重叠",
                self.desert_edge.1, self.grass_edge.0
            ));
        }

        // 插槽输出契约抽检：群系权重必须有限、非负且归一化为 1，水热通道位于 [0, 1]。
        let noise = Perlin::new(42);
        for (x, z) in [
            (0.0, 0.0),
            (-16384.0, 12288.0),
            (3264.5, -8192.25),
            (24576.0, 24576.0),
        ] {
            let s = foundation::sample_with(&noise, self, x, z, None);
            if !(0.0..=1.0).contains(&s.temperature)
                || !(0.0..=1.0).contains(&s.rainfall)
                || !(0.0..=1.0).contains(&s.soil)
                || !s.base_elevation.is_finite()
            {
                return Err(format!("自然基底插槽在 ({x}, {z}) 产出越界水热值"));
            }
            let sum = s.weights.sum();
            if (sum - 1.0).abs() > 1e-4 {
                return Err(format!("自然基底群系权重和在 ({x}, {z}) 不等于 1: {sum}"));
            }
            for biome in Biome::ALL {
                let w = s.weights.get(biome);
                if !w.is_finite() || !(0.0..=1.0).contains(&w) {
                    return Err(format!("群系 {} 权重非法: {w}", biome.name()));
                }
            }
        }
        Ok(())
    }
}

impl DynamicParams {
    fn encode_fields(&self, w: &mut Writer) {
        w.f32(self.day_cycle_seconds);
        w.f32(self.year_days);
        w.f32(self.front_scale_x);
        w.f32(self.front_scale_z);
        w.f32(self.front_drift_seconds);
        w.f32(self.high_elevation_lapse_c);
        w.f32(self.rain_front_threshold);
        w.f32(self.rain_front_width);
        w.f32(self.rain_climate_gain);
        w.f32(self.calm_front_width);
        w.f32(self.saturation_humidity_floor);
        w.f32(self.high_cirrus_panorama_weight);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, String> {
        Ok(Self {
            day_cycle_seconds: r.f32()?,
            year_days: r.f32()?,
            front_scale_x: r.f32()?,
            front_scale_z: r.f32()?,
            front_drift_seconds: r.f32()?,
            high_elevation_lapse_c: r.f32()?,
            rain_front_threshold: r.f32()?,
            rain_front_width: r.f32()?,
            rain_climate_gain: r.f32()?,
            calm_front_width: r.f32()?,
            saturation_humidity_floor: r.f32()?,
            high_cirrus_panorama_weight: r.f32()?,
        })
    }

    pub fn digest(&self) -> u64 {
        let mut w = Writer::new(48);
        self.encode_fields(&mut w);
        fnv1a(b"MC-DYNAMIC-PARAMS-V1", &w.finish())
    }

    /// 动态环境部件的总装插槽契约门禁：核验演化周期与天空光学插槽值域。
    pub fn validate_contract(&self) -> Result<(), String> {
        check_positive(
            "day_cycle_seconds",
            self.day_cycle_seconds,
            60.0,
            1_000_000.0,
        )?;
        check_positive("year_days", self.year_days, 1.0, 10_000.0)?;
        check_positive("front_scale_x", self.front_scale_x, 64.0, 1_000_000.0)?;
        check_positive("front_scale_z", self.front_scale_z, 64.0, 1_000_000.0)?;
        check_positive(
            "front_drift_seconds",
            self.front_drift_seconds,
            1.0,
            10_000_000.0,
        )?;
        check_positive(
            "high_elevation_lapse_c",
            self.high_elevation_lapse_c,
            0.0,
            0.2,
        )?;
        check_positive("rain_front_threshold", self.rain_front_threshold, -1.5, 1.5)?;
        check_positive("rain_front_width", self.rain_front_width, 0.01, 2.0)?;
        check_positive("rain_climate_gain", self.rain_climate_gain, 0.0, 2.0)?;
        check_positive("calm_front_width", self.calm_front_width, 0.01, 2.0)?;
        check_positive(
            "saturation_humidity_floor",
            self.saturation_humidity_floor,
            0.05,
            0.99,
        )?;
        check_positive(
            "high_cirrus_panorama_weight",
            self.high_cirrus_panorama_weight,
            0.0,
            1.0,
        )?;

        let site = EnvironmentSite {
            elevation: 140.0,
            temperature_c: 12.0,
            humidity: 0.85,
            rainfall: 0.7,
            front: 0.35,
        };
        for mode in AirMode::ALL {
            for t in [
                0.0,
                self.day_cycle_seconds * 0.25,
                self.day_cycle_seconds * 24.0,
            ] {
                let d = dynamic::evaluate_with(self, &DynamicOverride::default(), mode, t, site);
                for (label, v) in [
                    ("rain", d.rain),
                    ("ground", d.ground),
                    ("fog", d.fog),
                    ("overcast", d.overcast),
                    ("low_stratus", d.low_stratus),
                    ("mid_cumulus", d.mid_cumulus),
                    ("high_cirrus", d.high_cirrus),
                    ("cloud_cover", d.cloud_cover),
                ] {
                    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                        return Err(format!(
                            "动态环境插槽 {label}={v} 在模式 {} 越界",
                            mode.name()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// 工厂定型的自然基底标准件（`assets/parts/foundation.part`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoundationPart {
    pub revision: u32,
    pub params: FoundationParams,
}

impl Default for FoundationPart {
    fn default() -> Self {
        Self {
            revision: 1,
            params: FoundationParams::default(),
        }
    }
}

impl FoundationPart {
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        if self.revision == 0 {
            return Err("部件修订号 revision 不能为 0".into());
        }
        self.params.validate_contract()?;
        let mut w = Writer::new(96);
        w.bytes(FOUNDATION_PART_MAGIC);
        w.u16(PART_VERSION);
        w.u16(0); // flags 保留位
        w.u32(self.revision);
        self.params.encode_fields(&mut w);
        Ok(w.finish())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        if r.take(4)? != FOUNDATION_PART_MAGIC {
            return Err("不是自然基底部件文件（期待魔数 MCFD）".into());
        }
        let version = r.u16()?;
        if version != PART_VERSION {
            return Err(format!(
                "不支持的自然基底部件版本 {version}（期待 {PART_VERSION}）"
            ));
        }
        let flags = r.u16()?;
        if flags != 0 {
            return Err(format!("自然基底部件包含未知标志位: 0x{flags:04x}"));
        }
        let revision = r.u32()?;
        if revision == 0 {
            return Err("自然基底部件修订号 revision 不能为 0".into());
        }
        let params = FoundationParams::decode_fields(&mut r)?;
        r.finish()?;
        params.validate_contract()?;
        Ok(Self { revision, params })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = self.to_bytes()?;
        write_atomic(path, &bytes)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// 工厂定型的动态环境标准件（`assets/parts/dynamic.part`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicPart {
    pub revision: u32,
    pub params: DynamicParams,
}

impl Default for DynamicPart {
    fn default() -> Self {
        Self {
            revision: 1,
            params: DynamicParams::default(),
        }
    }
}

impl DynamicPart {
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        if self.revision == 0 {
            return Err("部件修订号 revision 不能为 0".into());
        }
        self.params.validate_contract()?;
        let mut w = Writer::new(60);
        w.bytes(DYNAMIC_PART_MAGIC);
        w.u16(PART_VERSION);
        w.u16(0); // flags 保留位
        w.u32(self.revision);
        self.params.encode_fields(&mut w);
        Ok(w.finish())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        if r.take(4)? != DYNAMIC_PART_MAGIC {
            return Err("不是动态环境部件文件（期待魔数 MCDY）".into());
        }
        let version = r.u16()?;
        if version != PART_VERSION {
            return Err(format!(
                "不支持的动态环境部件版本 {version}（期待 {PART_VERSION}）"
            ));
        }
        let flags = r.u16()?;
        if flags != 0 {
            return Err(format!("动态环境部件包含未知标志位: 0x{flags:04x}"));
        }
        let revision = r.u32()?;
        if revision == 0 {
            return Err("动态环境部件修订号 revision 不能为 0".into());
        }
        let params = DynamicParams::decode_fields(&mut r)?;
        r.finish()?;
        params.validate_contract()?;
        Ok(Self { revision, params })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = self.to_bytes()?;
        write_atomic(path, &bytes)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// 同目录临时文件写入 + 原子替换，防止留下半截部件资产文件。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("part.bin");
    let tmp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{}: {err}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foundation_part_round_trips_and_rejects_all_malformed_inputs() {
        let part = FoundationPart::default();
        let bytes = part.to_bytes().expect("default contract holds");
        assert_eq!(FoundationPart::from_bytes(&bytes).unwrap(), part);

        for cut in 0..bytes.len() {
            assert!(
                FoundationPart::from_bytes(&bytes[..cut]).is_err(),
                "truncation at {cut} must fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(FoundationPart::from_bytes(&trailing).is_err());

        let mut bad_magic = bytes.clone();
        bad_magic[0] = b'X';
        assert!(FoundationPart::from_bytes(&bad_magic).is_err());

        let mut bad_version = bytes.clone();
        bad_version[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(FoundationPart::from_bytes(&bad_version).is_err());

        let mut bad_flags = bytes.clone();
        bad_flags[6..8].copy_from_slice(&1u16.to_le_bytes());
        assert!(FoundationPart::from_bytes(&bad_flags).is_err());

        let mut zero_rev = bytes.clone();
        zero_rev[8..12].copy_from_slice(&0u32.to_le_bytes());
        assert!(FoundationPart::from_bytes(&zero_rev).is_err());

        let mut overlapped = FoundationPart::default();
        overlapped.params.desert_edge = (0.20, 0.50);
        overlapped.params.grass_edge = (0.45, 0.60);
        assert!(overlapped.to_bytes().is_err());
    }

    #[test]
    fn dynamic_part_round_trips_and_rejects_all_malformed_inputs() {
        let part = DynamicPart::default();
        let bytes = part.to_bytes().expect("default contract holds");
        assert_eq!(DynamicPart::from_bytes(&bytes).unwrap(), part);

        for cut in 0..bytes.len() {
            assert!(
                DynamicPart::from_bytes(&bytes[..cut]).is_err(),
                "truncation at {cut} must fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(1);
        assert!(DynamicPart::from_bytes(&trailing).is_err());

        let mut bad_version = bytes.clone();
        bad_version[4..6].copy_from_slice(&99u16.to_le_bytes());
        assert!(DynamicPart::from_bytes(&bad_version).is_err());

        let mut bad_flags = bytes.clone();
        bad_flags[6..8].copy_from_slice(&4u16.to_le_bytes());
        assert!(DynamicPart::from_bytes(&bad_flags).is_err());

        let mut invalid = DynamicPart::default();
        invalid.params.high_cirrus_panorama_weight = 1.5;
        assert!(invalid.to_bytes().is_err());
    }
}
