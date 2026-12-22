//! 统一多工位状态机：管理入驻部件工位、通道目录、参数旋钮、差值基线与因果链探针读数。

use std::path::Path;

use mc_nature::{
    AirMode, Biome, BoundedDomain, DAY_CYCLE_SECONDS, DynamicChannel, DynamicOverride, DynamicPart,
    FieldGrid, FoundationChannel, FoundationPart, NatureModel,
};
use mc_terrain::terrain::{CavePolicy, Terrain, TerrainConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationId {
    Foundation,
    Dynamic,
    Terrain,
}

impl StationId {
    pub const ALL: [Self; 3] = [Self::Foundation, Self::Dynamic, Self::Terrain];

    pub fn parse(name: &str) -> Result<Self, String> {
        match name.to_ascii_lowercase().as_str() {
            "foundation" | "base" => Ok(Self::Foundation),
            "dynamic" | "weather" | "env" => Ok(Self::Dynamic),
            "terrain" | "relief" => Ok(Self::Terrain),
            _ => Err(format!(
                "未知工位 `{name}`；可选：foundation、dynamic、terrain"
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Foundation => "foundation",
            Self::Dynamic => "dynamic",
            Self::Terrain => "terrain",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Foundation => Self::Dynamic,
            Self::Dynamic => Self::Terrain,
            Self::Terrain => Self::Foundation,
        }
    }
}

/// 下游地形物化耦合核验通道。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainChannel {
    GroundHeight,
    WaterDepth,
    CaveAllowance,
    TreeHabitat,
    GrassHabitat,
    LavenderHabitat,
}

impl TerrainChannel {
    pub const ALL: [Self; 6] = [
        Self::GroundHeight,
        Self::WaterDepth,
        Self::CaveAllowance,
        Self::TreeHabitat,
        Self::GrassHabitat,
        Self::LavenderHabitat,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::GroundHeight => "ground_height",
            Self::WaterDepth => "water_depth",
            Self::CaveAllowance => "cave_allowance",
            Self::TreeHabitat => "tree_habitat",
            Self::GrassHabitat => "grass_habitat",
            Self::LavenderHabitat => "lavender_habitat",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScale {
    /// 连续单调量 `[min, max]`（蓝 → 青 → 绿 → 黄 → 橙）。
    Sequential(i32, i32),
    /// 围绕 0 对称的正负发散量 `[-limit, +limit]`（深蓝 ← 灰白 → 砖红）。
    Diverging(i32),
    /// 九类主导群系离散调色板。
    CategoricalBiome,
}

impl ColorScale {
    pub fn range_f32(self) -> (f32, f32) {
        match self {
            Self::Sequential(lo, hi) => (lo as f32 / 100.0, hi as f32 / 100.0),
            Self::Diverging(lim) => (-(lim as f32) / 100.0, lim as f32 / 100.0),
            Self::CategoricalBiome => (0.0, 8.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnyChannel {
    Foundation(FoundationChannel),
    Dynamic(DynamicChannel),
    Terrain(TerrainChannel),
}

impl AnyChannel {
    pub fn for_station(station: StationId) -> Vec<Self> {
        match station {
            StationId::Foundation => {
                let mut list: Vec<Self> = FoundationChannel::CORE
                    .into_iter()
                    .map(Self::Foundation)
                    .collect();
                for b in Biome::ALL {
                    list.push(Self::Foundation(FoundationChannel::BiomeWeight(b)));
                }
                list
            }
            StationId::Dynamic => DynamicChannel::ALL.into_iter().map(Self::Dynamic).collect(),
            StationId::Terrain => TerrainChannel::ALL.into_iter().map(Self::Terrain).collect(),
        }
    }

    pub fn parse(station: StationId, name: &str) -> Result<Self, String> {
        let lower = name.to_ascii_lowercase();
        let candidates = Self::for_station(station);
        candidates
            .iter()
            .copied()
            .find(|c| c.name() == lower)
            .ok_or_else(|| {
                let valid: Vec<&str> = candidates.iter().map(|c| c.name()).collect();
                format!(
                    "工位 {} 不存在通道 `{name}`；可选：{}",
                    station.name(),
                    valid.join(", ")
                )
            })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Foundation(c) => c.name(),
            Self::Dynamic(c) => c.name(),
            Self::Terrain(c) => c.name(),
        }
    }

    pub fn scale(self) -> ColorScale {
        match self {
            Self::Foundation(c) => match c {
                FoundationChannel::Continent | FoundationChannel::Uplift => {
                    ColorScale::Diverging(110)
                }
                FoundationChannel::WindDrift => ColorScale::Diverging(60),
                FoundationChannel::OrographicRise => ColorScale::Diverging(80),
                FoundationChannel::BaseElevation => ColorScale::Sequential(9500, 24000),
                FoundationChannel::DominantBiomeIndex => ColorScale::CategoricalBiome,
                _ => ColorScale::Sequential(0, 100),
            },
            Self::Dynamic(c) => match c {
                DynamicChannel::Elevation => ColorScale::Sequential(9500, 32000),
                DynamicChannel::TemperatureC => ColorScale::Diverging(4500),
                DynamicChannel::Front => ColorScale::Diverging(100),
                _ => ColorScale::Sequential(0, 100),
            },
            Self::Terrain(c) => match c {
                TerrainChannel::GroundHeight => ColorScale::Sequential(8000, 34000),
                TerrainChannel::WaterDepth => ColorScale::Sequential(0, 4000),
                _ => ColorScale::Sequential(0, 100),
            },
        }
    }
}

pub struct KnobSpec {
    pub station: StationId,
    pub key: &'static str,
    pub step: f32,
    pub get: fn(&Workbench) -> f32,
    pub set: fn(&mut Workbench, f32),
}

pub const KNOBS: &[KnobSpec] = &[
    // Foundation knobs (18)
    KnobSpec {
        station: StationId::Foundation,
        key: "warp_scale",
        step: 200.0,
        get: |w| w.active.foundation.warp_scale,
        set: |w, v| w.active.foundation.warp_scale = v.max(64.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "warp_amp",
        step: 50.0,
        get: |w| w.active.foundation.warp_amp,
        set: |w, v| w.active.foundation.warp_amp = v.max(0.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "continent_scale",
        step: 2000.0,
        get: |w| w.active.foundation.continent_scale,
        set: |w, v| w.active.foundation.continent_scale = v.max(256.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "continent_uplift_gain",
        step: 0.02,
        get: |w| w.active.foundation.continent_uplift_gain,
        set: |w, v| w.active.foundation.continent_uplift_gain = v.clamp(0.0, 4.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "uplift_scale",
        step: 500.0,
        get: |w| w.active.foundation.uplift_scale,
        set: |w, v| w.active.foundation.uplift_scale = v.max(128.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "coast_scale",
        step: 100.0,
        get: |w| w.active.foundation.coast_scale,
        set: |w, v| w.active.foundation.coast_scale = v.max(64.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "moisture_scale",
        step: 500.0,
        get: |w| w.active.foundation.moisture_scale,
        set: |w, v| w.active.foundation.moisture_scale = v.max(128.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "province_scale",
        step: 1000.0,
        get: |w| w.active.foundation.province_scale,
        set: |w, v| w.active.foundation.province_scale = v.max(128.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "latitude_half_period",
        step: 2048.0,
        get: |w| w.active.foundation.latitude_half_period,
        set: |w, v| w.active.foundation.latitude_half_period = v.max(512.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "longitude_period",
        step: 4096.0,
        get: |w| w.active.foundation.longitude_period,
        set: |w, v| w.active.foundation.longitude_period = v.max(512.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "orographic_rise_gain",
        step: 0.02,
        get: |w| w.active.foundation.orographic_rise_gain,
        set: |w, v| w.active.foundation.orographic_rise_gain = v.clamp(0.0, 4.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "rain_shadow_loss",
        step: 0.02,
        get: |w| w.active.foundation.rain_shadow_loss,
        set: |w, v| w.active.foundation.rain_shadow_loss = v.clamp(0.0, 4.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "latitude_cooling",
        step: 0.02,
        get: |w| w.active.foundation.latitude_cooling,
        set: |w, v| w.active.foundation.latitude_cooling = v.clamp(0.0, 2.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "elevation_lapse_rate",
        step: 0.0005,
        get: |w| w.active.foundation.elevation_lapse_rate,
        set: |w, v| w.active.foundation.elevation_lapse_rate = v.clamp(0.0, 0.1),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "soil_temp_evaporation",
        step: 0.01,
        get: |w| w.active.foundation.soil_temp_evaporation,
        set: |w, v| w.active.foundation.soil_temp_evaporation = v.clamp(0.0, 1.0),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "volcanic_ramp_lo",
        step: 0.02,
        get: |w| w.active.foundation.volcanic_ramp.0,
        set: |w, v| w.active.foundation.volcanic_ramp.0 = v.clamp(-0.95, 0.95),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "desert_edge_hi",
        step: 0.01,
        get: |w| w.active.foundation.desert_edge.1,
        set: |w, v| w.active.foundation.desert_edge.1 = v.clamp(0.05, 0.90),
    },
    KnobSpec {
        station: StationId::Foundation,
        key: "grass_edge_lo",
        step: 0.01,
        get: |w| w.active.foundation.grass_edge.0,
        set: |w, v| w.active.foundation.grass_edge.0 = v.clamp(0.05, 0.90),
    },
    // Dynamic knobs (15: 12 params + 3 live overrides)
    KnobSpec {
        station: StationId::Dynamic,
        key: "year_days",
        step: 2.0,
        get: |w| w.active.dynamic.year_days,
        set: |w, v| w.active.dynamic.year_days = v.clamp(1.0, 1000.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "front_scale_x",
        step: 200.0,
        get: |w| w.active.dynamic.front_scale_x,
        set: |w, v| w.active.dynamic.front_scale_x = v.max(64.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "front_scale_z",
        step: 200.0,
        get: |w| w.active.dynamic.front_scale_z,
        set: |w, v| w.active.dynamic.front_scale_z = v.max(64.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "front_drift_seconds",
        step: 600.0,
        get: |w| w.active.dynamic.front_drift_seconds,
        set: |w, v| w.active.dynamic.front_drift_seconds = v.max(60.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "high_elevation_lapse_c",
        step: 0.002,
        get: |w| w.active.dynamic.high_elevation_lapse_c,
        set: |w, v| w.active.dynamic.high_elevation_lapse_c = v.clamp(0.0, 0.2),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "rain_front_threshold",
        step: 0.02,
        get: |w| w.active.dynamic.rain_front_threshold,
        set: |w, v| w.active.dynamic.rain_front_threshold = v.clamp(-1.2, 1.2),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "rain_front_width",
        step: 0.02,
        get: |w| w.active.dynamic.rain_front_width,
        set: |w, v| w.active.dynamic.rain_front_width = v.clamp(0.02, 2.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "rain_climate_gain",
        step: 0.02,
        get: |w| w.active.dynamic.rain_climate_gain,
        set: |w, v| w.active.dynamic.rain_climate_gain = v.clamp(0.0, 2.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "calm_front_width",
        step: 0.01,
        get: |w| w.active.dynamic.calm_front_width,
        set: |w, v| w.active.dynamic.calm_front_width = v.clamp(0.02, 2.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "saturation_humidity_floor",
        step: 0.01,
        get: |w| w.active.dynamic.saturation_humidity_floor,
        set: |w, v| w.active.dynamic.saturation_humidity_floor = v.clamp(0.10, 0.98),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "high_cirrus_panorama_weight",
        step: 0.02,
        get: |w| w.active.dynamic.high_cirrus_panorama_weight,
        set: |w, v| w.active.dynamic.high_cirrus_panorama_weight = v.clamp(0.0, 1.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "override_temp_c",
        step: 1.0,
        get: |w| w.active.overrides.temperature_offset_c,
        set: |w, v| w.active.overrides.temperature_offset_c = v.clamp(-40.0, 40.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "override_humidity",
        step: 0.03,
        get: |w| w.active.overrides.humidity_offset,
        set: |w, v| w.active.overrides.humidity_offset = v.clamp(-1.0, 1.0),
    },
    KnobSpec {
        station: StationId::Dynamic,
        key: "override_front",
        step: 0.05,
        get: |w| w.active.overrides.front_offset,
        set: |w, v| w.active.overrides.front_offset = v.clamp(-1.5, 1.5),
    },
];

pub struct Workbench {
    pub station: StationId,
    pub channel_index: usize,
    pub knob_index: usize,
    pub domain: BoundedDomain,
    pub air_mode: AirMode,
    pub elapsed_seconds: f32,
    pub playing: bool,
    pub time_speed: f32,
    pub diff_mode: bool,
    pub cursor_norm: (f32, f32),
    pub foundation_rev: u32,
    pub dynamic_rev: u32,
    pub baseline: NatureModel,
    pub active: NatureModel,
    pub status_line: String,
}

impl Workbench {
    pub fn load_or_default(
        parts_dir: &Path,
        seed: u32,
        station: StationId,
    ) -> Result<Self, String> {
        let f_path = parts_dir.join("foundation.part");
        let f_part = if f_path.exists() {
            FoundationPart::load(&f_path)?
        } else {
            FoundationPart::default()
        };
        let d_path = parts_dir.join("dynamic.part");
        let d_part = if d_path.exists() {
            DynamicPart::load(&d_path)?
        } else {
            DynamicPart::default()
        };

        let mut baseline = NatureModel::new(seed);
        baseline.foundation = f_part.params;
        baseline.dynamic = d_part.params;
        let active = baseline.clone();
        let default_channel = match station {
            StationId::Foundation => 13, // rainfall
            StationId::Dynamic => 19,    // cloud_cover
            StationId::Terrain => 0,     // ground_height
        };

        Ok(Self {
            station,
            channel_index: default_channel,
            knob_index: 0,
            domain: BoundedDomain::new(0.0, 0.0, 16_384.0, 192),
            air_mode: AirMode::Auto,
            elapsed_seconds: DAY_CYCLE_SECONDS * 0.25,
            playing: false,
            time_speed: 1800.0,
            diff_mode: false,
            cursor_norm: (0.5, 0.5),
            foundation_rev: f_part.revision,
            dynamic_rev: d_part.revision,
            baseline,
            active,
            status_line: "READY | TAB STATION | [/] CHANNEL | D DIFF | F5 STAMP PART".into(),
        })
    }

    pub fn channels(&self) -> Vec<AnyChannel> {
        AnyChannel::for_station(self.station)
    }

    pub fn current_channel(&self) -> AnyChannel {
        let list = self.channels();
        list[self.channel_index % list.len()]
    }

    pub fn set_station(&mut self, next: StationId) {
        self.station = next;
        self.channel_index = 0;
        self.knob_index = 0;
    }

    pub fn station_knobs(&self) -> Vec<&'static KnobSpec> {
        let target = match self.station {
            StationId::Foundation | StationId::Terrain => StationId::Foundation,
            StationId::Dynamic => StationId::Dynamic,
        };
        KNOBS.iter().filter(|k| k.station == target).collect()
    }

    pub fn apply_kv(&mut self, kv: &str) -> Result<(), String> {
        let (key, val_str) = kv
            .split_once('=')
            .ok_or_else(|| format!("参数覆盖格式应为 key=value，收到: `{kv}`"))?;
        let val: f32 = val_str
            .parse()
            .map_err(|_| format!("参数 `{key}` 的数值非法: `{val_str}`"))?;
        let knob = KNOBS
            .iter()
            .find(|k| k.key.eq_ignore_ascii_case(key.trim()))
            .ok_or_else(|| {
                let all: Vec<&str> = KNOBS.iter().map(|k| k.key).collect();
                format!("未知参数旋钮 `{key}`；可调项：{}", all.join(", "))
            })?;
        (knob.set)(self, val);
        Ok(())
    }

    pub fn reset_active(&mut self) {
        self.active.foundation = self.baseline.foundation;
        self.active.dynamic = self.baseline.dynamic;
        self.active.overrides = DynamicOverride::default();
        self.status_line = "RESET TO STAMPED BASELINE".into();
    }

    pub fn contract_status(&self) -> Result<(), String> {
        self.active.foundation.validate_contract()?;
        self.active.dynamic.validate_contract()?;
        Ok(())
    }

    pub fn stamp_current(&mut self, parts_dir: &Path) -> Result<String, String> {
        self.contract_status()?;
        let msg = match self.station {
            StationId::Foundation | StationId::Terrain => {
                if self.active.foundation != self.baseline.foundation
                    || !parts_dir.join("foundation.part").exists()
                {
                    self.foundation_rev +=
                        usize::from(parts_dir.join("foundation.part").exists()) as u32;
                }
                let part = FoundationPart {
                    revision: self.foundation_rev,
                    params: self.active.foundation,
                };
                let path = parts_dir.join("foundation.part");
                part.save(&path)?;
                self.baseline.foundation = self.active.foundation;
                format!(
                    "STAMPED FOUNDATION REV {} ({:016X})",
                    part.revision,
                    part.params.digest()
                )
            }
            StationId::Dynamic => {
                if self.active.dynamic != self.baseline.dynamic
                    || !parts_dir.join("dynamic.part").exists()
                {
                    self.dynamic_rev += usize::from(parts_dir.join("dynamic.part").exists()) as u32;
                }
                let part = DynamicPart {
                    revision: self.dynamic_rev,
                    params: self.active.dynamic,
                };
                let path = parts_dir.join("dynamic.part");
                part.save(&path)?;
                self.baseline.dynamic = self.active.dynamic;
                format!(
                    "STAMPED DYNAMIC REV {} ({:016X})",
                    part.revision,
                    part.params.digest()
                )
            }
        };
        self.status_line = msg.clone();
        Ok(msg)
    }

    pub fn cursor_world(&self) -> (f32, f32) {
        let (nx, nz) = self.cursor_norm;
        let x = self.domain.center_x + (nx.clamp(0.0, 1.0) * 2.0 - 1.0) * self.domain.half_extent;
        let z = self.domain.center_z + (nz.clamp(0.0, 1.0) * 2.0 - 1.0) * self.domain.half_extent;
        (x, z)
    }

    pub fn eval_model_grid(&self, model: &NatureModel, channel: AnyChannel) -> FieldGrid {
        match channel {
            AnyChannel::Foundation(c) => model.foundation_grid(self.domain, c),
            AnyChannel::Dynamic(c) => {
                model.dynamic_grid(self.domain, self.air_mode, self.elapsed_seconds, c)
            }
            AnyChannel::Terrain(c) => {
                let terrain = Terrain::new(
                    TerrainConfig::from_seed(model.seed)
                        .with_biome(model.forced_biome)
                        .with_foundation(model.foundation)
                        .with_dynamic(model.dynamic),
                );
                let n = self.domain.resolution;
                let mut values = Vec::with_capacity(n * n);
                for iz in 0..n {
                    for ix in 0..n {
                        let (x, z) = self.domain.coords(ix, iz);
                        let info = terrain.relief_info(x, z);
                        let v = match c {
                            TerrainChannel::GroundHeight => info.height as f32,
                            TerrainChannel::WaterDepth => {
                                info.water_level.saturating_sub(info.height) as f32
                            }
                            TerrainChannel::CaveAllowance => match info.cave_policy {
                                CavePolicy::Allowed => 1.0,
                                CavePolicy::UndergroundOnly { .. } => 0.5,
                                CavePolicy::Disabled => 0.0,
                            },
                            TerrainChannel::TreeHabitat => info.habitat.trees,
                            TerrainChannel::GrassHabitat => info.habitat.grass,
                            TerrainChannel::LavenderHabitat => info.habitat.lavender,
                        };
                        values.push(v);
                    }
                }
                FieldGrid {
                    domain: self.domain,
                    values,
                }
            }
        }
    }

    pub fn eval_display_grid(&self) -> (FieldGrid, ColorScale) {
        let ch = self.current_channel();
        let active_grid = self.eval_model_grid(&self.active, ch);
        if !self.diff_mode {
            return (active_grid, ch.scale());
        }
        let base_grid = self.eval_model_grid(&self.baseline, ch);
        let diff = active_grid.diff(&base_grid);
        let stats = diff.stats();
        let max_abs = stats.min.abs().max(stats.max.abs()).max(0.01);
        let scaled_limit = ((max_abs * 100.0).ceil() as i32).max(1);
        (diff, ColorScale::Diverging(scaled_limit))
    }

    /// 游标位置的完整因果推导链报告（用于仪表盘右侧读数与 CLI `inspect`）。
    pub fn probe_lines(&self, x: f32, z: f32) -> Vec<String> {
        let f = self.active.sample_foundation(x, z);
        let d = self
            .active
            .sample_dynamic(self.air_mode, x, z, self.elapsed_seconds);
        let (dom, dom_w) = f.weights.dominant();
        let day = (self.elapsed_seconds / DAY_CYCLE_SECONDS).floor() as i32;
        let hour = (self.elapsed_seconds.rem_euclid(DAY_CYCLE_SECONDS)) / 3600.0;

        let mut lines = vec![
            format!("PROBE X {:+.0}  Z {:+.0}  SEED {}", x, z, self.active.seed),
            format!(
                "BIOME {} ({:.2})  PLAT {:.2}",
                dom.name().to_uppercase(),
                dom_w,
                f.plateau
            ),
            format!(
                "CONT {:+.2}  FOLD {:+.2}  LIFT {:+.2}",
                f.continent, f.fold, f.uplift
            ),
            format!(
                "LAT {:.2}  WIND {:+.2}  ELEV {:.0}M",
                f.latitude, f.wind_drift, f.base_elevation
            ),
            format!(
                "RISE {:+.2}  SHAD {:.2}  OCEAN {:.2}",
                f.orographic_rise, f.rain_shadow, f.ocean
            ),
            format!(
                "TEMP {:.2}  VAPOR {:.2}  RAIN {:.2}",
                f.temperature, f.vapor, f.rainfall
            ),
            format!(
                "SOIL {:.2}  KARST {:.2}  VOLC {:.2}",
                f.soil, f.limestone, f.volcanic_province
            ),
            format!(
                "--- DYNAMIC DAY {} {:04.1}H ({}) ---",
                day,
                hour,
                self.air_mode.name().to_uppercase()
            ),
            format!(
                "AIR {:.1}C  HUM {:.2}  FRONT {:+.2}",
                d.site.temperature_c, d.site.humidity, d.site.front
            ),
            format!(
                "WINT {:.2}  DAWN {:.2}  HEAT {:.2}",
                d.winter, d.dawn, d.solar_heating
            ),
            format!(
                "RAIN {:.2}  MIST {:.2}  GFOG {:.2}",
                d.rain, d.winter_mist, d.ground
            ),
            format!(
                "SFOG {:.2}  FOG  {:.2}  OVRC {:.2}",
                d.saturation_fog, d.fog, d.overcast
            ),
            format!(
                "CLD LOW {:.2} MID {:.2} HIGH {:.2}",
                d.low_stratus, d.mid_cumulus, d.high_cirrus
            ),
            format!("PANORAMA COVER {:.2}", d.cloud_cover),
        ];

        if self.station == StationId::Terrain {
            let terrain = Terrain::new(
                TerrainConfig::from_seed(self.active.seed)
                    .with_foundation(self.active.foundation)
                    .with_dynamic(self.active.dynamic),
            );
            let r = terrain.relief_info(x, z);
            lines.push("--- TERRAIN COUPLING ---".into());
            lines.push(format!("GROUND {}M  WATER {}M", r.height, r.water_level));
            lines.push(format!(
                "HAB TREE {:.2} GRS {:.2} LAV {:.2}",
                r.habitat.trees, r.habitat.grass, r.habitat.lavender
            ));
        }
        lines
    }
}
