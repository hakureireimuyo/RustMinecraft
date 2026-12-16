//! 地形调参入口。长度和高差以米计，fade 为特征从出现到完全展开的气候权重。
//! 每次调整生成结果后同步更新生成语义和瓦片摘要版本。

use super::smoothstep;

pub(super) struct Relief {
    pub elevation: f32,
    pub scale: f32,
    pub amplitude: f32,
    pub detail_scale: f32,
    pub detail_amplitude: f32,
}

pub(super) struct Fade {
    pub start: f32,
    pub full: f32,
}

impl Fade {
    pub fn contribution(&self, weight: f32) -> f32 {
        weight * smoothstep(weight, self.start, self.full)
    }
}

pub(super) const PLAINS: Relief = Relief {
    elevation: 112.0, scale: 1800.0, amplitude: 20.0,
    detail_scale: 520.0, detail_amplitude: 4.0,
};
pub(super) const BASIN_SCALE: f32 = 1500.0;
pub(super) const BASIN_DEPTH: f32 = 16.0;
pub(super) const PLAINS_TREES: f32 = 1.0;

pub(super) const DESERT: Relief = Relief {
    elevation: 124.0, scale: 2300.0, amplitude: 16.0,
    detail_scale: 780.0, detail_amplitude: 3.0,
};
pub(super) const DUNES: Fade = Fade { start: 0.12, full: 0.88 };
pub(super) const DUNE_WAVELENGTH: f32 = 84.0;
pub(super) const DUNE_HEIGHT: f32 = 22.0;
pub(super) const DUNE_CREST: f32 = 0.68;
pub(super) const MESA: Fade = Fade { start: 0.50, full: 0.95 };
pub(super) const MESA_REGION: f32 = 2600.0;
pub(super) const MESA_GAIN: f32 = 1.0;
pub(super) const MESA_ROCK_HEIGHT: f32 = 6.0;

pub(super) const STEPPE_RELIEF: Relief = Relief {
    elevation: 114.0, scale: 1700.0, amplitude: 14.0,
    detail_scale: 460.0, detail_amplitude: 3.0,
};
pub(super) const STEPPE_SWALE_SCALE: f32 = 680.0;
pub(super) const STEPPE_SWALE_DEPTH: f32 = 6.0;
pub(super) const STEPPE_SURFACE: f32 = 0.45;

pub(super) const KARST: Relief = Relief {
    elevation: 140.0, scale: 2000.0, amplitude: 15.0,
    detail_scale: 520.0, detail_amplitude: 3.0,
};
pub(super) const TOWERS: Fade = Fade { start: 0.28, full: 0.95 };
pub(super) const KARST_CELL: f32 = 150.0;
pub(super) const TOWER_RADIUS: (f32, f32) = (34.0, 60.35);
pub(super) const TOWER_HEIGHT: (f32, f32) = (44.0, 93.0);
pub(super) const TOWER_ROCK_HEIGHT: f32 = 6.0;
pub(super) const KARST_TREES: f32 = 0.35;

pub(super) const ALPINE: Relief = Relief {
    elevation: 215.0, scale: 2600.0, amplitude: 52.0,
    detail_scale: 1100.0, detail_amplitude: 30.0,
};
pub(super) const VALLEYS: Fade = Fade { start: 0.10, full: 0.96 };
pub(super) const VALLEY_SCALE: f32 = 1700.0;
pub(super) const VALLEY_WIDTH: (f32, f32) = (0.055, 0.32);
pub(super) const VALLEY_DEPTH: (f32, f32) = (55.0, 80.0);
pub(super) const ICE_COVER: Fade = Fade { start: 0.32, full: 0.86 };

pub(super) const VOLCANIC: Relief = Relief {
    elevation: 162.0, scale: 2300.0, amplitude: 22.0,
    detail_scale: 720.0, detail_amplitude: 4.0,
};
pub(super) const CONES: Fade = Fade { start: 0.50, full: 0.98 };
pub(super) const VOLCANO_CELL: f32 = 1100.0;
// 单格选址，最大半径必须小于格宽的 1/4。
pub(super) const CONE_RADIUS: (f32, f32) = (105.0, 182.5);
pub(super) const CONE_HEIGHT: (f32, f32) = (70.0, 122.5);
pub(super) const CRATER_DEPTH_RATIO: f32 = 0.56;

// 中间地貌的波长与相对高差。权重接近纯群系时自然退去。
pub(super) const STEPPE: (f32, f32) = (360.0, 9.0);
pub(super) const FOOTHILLS: (f32, f32) = (680.0, 26.0);
pub(super) const LIMESTONE_HILLS: (f32, f32) = (330.0, 14.0);
pub(super) const ASH_SLOPES: (f32, f32) = (470.0, 16.0);
pub(super) const STEPPE_TREES: f32 = 0.12;
pub(super) const WOODLAND_SCALE: f32 = 390.0;
pub(super) const MEADOW_SCALE: f32 = 95.0;
