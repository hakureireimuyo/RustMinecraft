use glam::Vec3;

use super::super::arguments;
use super::BlockCloudSpace;
use super::field::CLOUD_BASE_WORLD_Y;
use super::mesh::BASE_HEIGHT;
use super::voxel::{ArchetypeChoice, CloudArchetype};
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space};

pub const NAME: &str = "block-cloud";
pub const DESCRIPTION: &str =
    "风格化方块云系：四向正交网格粗长方盒、32方位视线图集与4.8..90km画家算法子母簇叠绘";
pub const HELP: &str =
    "  block-cloud --seed --mode sky|near|atlas --player-y -500..4000 --archetype auto|cumulus|stratocumulus|tower --layer all|1|2|3|1+3 --slices 1..64 --count 1..5 --erosion 0..1 --sun-azimuth --sun-elevation --haze --warmth --exposure --yaw --pitch --distance --fov --target
    --mode sky（默认）：所有云块在世界 XZ 平面严格锁死 0/90/180/270° 四个正交朝向对齐方块坐标轴，配合 32 档视线方位图集在 4.8..90km 按距离由远及近贴片叠绘（画家算法）。
    --player-y 设置玩家世界高度（默认 120m，云底在 1000m）；view 窗口支持 W/S 或 ↑/↓ 升降玩家高度、M 切模式、N 换种子、[ / ] 转太阳。
    space-lab capture block-cloud --seed 7 --mode sky --player-y 120 --width 640 --height 360";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Sky,
    Near,
    Atlas,
}

impl ViewMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sky => "sky",
            Self::Near => "near",
            Self::Atlas => "atlas",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Sky => Self::Near,
            Self::Near => Self::Atlas,
            Self::Atlas => Self::Sky,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    All,
    First,
    Second,
    Third,
    WithoutMiddle,
}

impl Layer {
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::First => "1",
            Self::Second => "2",
            Self::Third => "3",
            Self::WithoutMiddle => "1+3",
        }
    }

    pub const fn mask(self) -> [bool; 3] {
        match self {
            Self::All => [true, true, true],
            Self::First => [true, false, false],
            Self::Second => [false, true, false],
            Self::Third => [false, false, true],
            Self::WithoutMiddle => [true, false, true],
        }
    }

    pub const fn visibility(self) -> [f32; 3] {
        let [a, b, c] = self.mask();
        [a as u8 as f32, b as u8 as f32, c as u8 as f32]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockCloudConfig {
    pub seed: u32,
    pub mode: ViewMode,
    pub player_y: f32,
    pub archetype: ArchetypeChoice,
    pub layer: Layer,
    pub slices: u32,
    pub count: u32,
    pub erosion: f32,
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub haze: f32,
    pub warmth: f32,
    pub exposure: f32,
    pub(super) yaw: Option<f32>,
    pub(super) pitch: Option<f32>,
    pub(super) distance: Option<f32>,
    pub(super) fov: Option<f32>,
    pub(super) target: Option<[f32; 3]>,
}

impl Default for BlockCloudConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            mode: ViewMode::Sky,
            player_y: 120.0,
            archetype: ArchetypeChoice::Auto,
            layer: Layer::All,
            slices: 64,
            count: 1,
            erosion: 0.35,
            sun_azimuth: -146.0,
            sun_elevation: 42.0,
            haze: 1.0,
            warmth: 1.0,
            exposure: 1.0,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl BlockCloudConfig {
    pub(in crate::experiments) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(BlockCloudSpace::new(gpu, format, common, self)?))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--mode" => {
                    config.mode = match value {
                        "sky" => ViewMode::Sky,
                        "near" => ViewMode::Near,
                        "atlas" => ViewMode::Atlas,
                        _ => {
                            return Err(format!(
                                "`--mode` 收到 `{value}`；请用 sky（等距远景天空带）、near（三维原型近景）或 atlas（多视角图集检视）"
                            ));
                        }
                    }
                }
                "--player-y" => {
                    config.player_y = arguments::ranged_f32(flag, value, -500.0, 4_000.0)?;
                }
                "--archetype" => {
                    config.archetype = match value {
                        "auto" => ArchetypeChoice::Auto,
                        "cumulus" => ArchetypeChoice::Fixed(CloudArchetype::Cumulus),
                        "stratocumulus" => ArchetypeChoice::Fixed(CloudArchetype::Stratocumulus),
                        "tower" => ArchetypeChoice::Fixed(CloudArchetype::Tower),
                        _ => {
                            return Err(format!(
                                "`--archetype` 收到 `{value}`；请用 auto、cumulus、stratocumulus 或 tower"
                            ));
                        }
                    }
                }
                "--layer" => {
                    config.layer = match value {
                        "all" => Layer::All,
                        "1" => Layer::First,
                        "2" => Layer::Second,
                        "3" => Layer::Third,
                        "1+3" => Layer::WithoutMiddle,
                        _ => {
                            return Err(format!(
                                "`--layer` 收到 `{value}`；请用 1（>34km）、2（14..34km）、3（4.5..14km）、1+3 或 all"
                            ));
                        }
                    }
                }
                "--slices" => {
                    config.slices = arguments::u32_value(flag, value)?;
                    if !(1..=64).contains(&config.slices) {
                        return Err(format!("`--slices` 需要在 1..=64 内，收到 `{value}`"));
                    }
                }
                "--count" => {
                    config.count = arguments::u32_value(flag, value)?;
                    if !(1..=5).contains(&config.count) {
                        return Err(format!("`--count` 需要在 1..=5 内，收到 `{value}`"));
                    }
                }
                "--erosion" => config.erosion = arguments::ranged_f32(flag, value, 0.0, 1.0)?,
                "--sun-azimuth" => {
                    config.sun_azimuth = arguments::ranged_f32(flag, value, -180.0, 180.0)?;
                }
                "--sun-elevation" => {
                    config.sun_elevation = arguments::ranged_f32(flag, value, 3.0, 85.0)?;
                }
                "--haze" => config.haze = arguments::ranged_f32(flag, value, 0.0, 1.5)?,
                "--warmth" => config.warmth = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--exposure" => config.exposure = arguments::ranged_f32(flag, value, 0.25, 3.0)?,
                "--yaw" => config.yaw = Some(arguments::finite(flag, value)?),
                "--pitch" => config.pitch = Some(arguments::ranged_f32(flag, value, -85.0, 85.0)?),
                "--distance" => {
                    config.distance = Some(arguments::ranged_f32(flag, value, 0.1, 10_000.0)?);
                }
                "--fov" => config.fov = Some(arguments::ranged_f32(flag, value, 10.0, 140.0)?),
                "--target" => config.target = Some(arguments::target(value)?),
                other => {
                    return Err(format!(
                        "block-cloud 不接受选项 `{other}`；可用 --mode sky|near|atlas 切换观察模式，用 --player-y 调整玩家世界高度"
                    ));
                }
            }
        }
        let _ = CLOUD_BASE_WORLD_Y;
        Ok(config)
    }
}

pub(super) fn default_camera_for(config: &BlockCloudConfig, band_window: [f32; 2]) -> OrbitCamera {
    let mut camera = match config.mode {
        ViewMode::Sky => {
            let mid_band = 0.5 * (band_window[0] + band_window[1]);
            let default_pitch = (-mid_band - 8.0).clamp(-35.0, 35.0);
            OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, default_pitch, 55.0)
        }
        ViewMode::Atlas => OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, -17.6, 55.0),
        ViewMode::Near => {
            let target = config.target.map(Vec3::from_array).unwrap_or(Vec3::new(
                0.0,
                BASE_HEIGHT + 11.0,
                0.0,
            ));
            let distance = 112.0 + 76.0 * (config.count.saturating_sub(1)) as f32;
            OrbitCamera::new(target, distance, 28.0, -8.0, 45.0)
        }
    };
    arguments::apply_camera(
        &mut camera,
        config.yaw,
        config.pitch,
        config.distance,
        config.fov,
        config.target,
    );
    camera
}
