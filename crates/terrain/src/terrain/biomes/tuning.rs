//! 地形调参入口。长度和高差以米计，fade 为特征从出现到完全展开的气候权重。
//! 每次调整生成结果后同步更新生成语义和瓦片摘要版本。

use super::smoothstep;

pub struct Relief {
    pub elevation: f32,
    pub scale: f32,
    pub amplitude: f32,
    pub detail_scale: f32,
    pub detail_amplitude: f32,
}

pub struct Fade {
    pub start: f32,
    pub full: f32,
}

impl Fade {
    pub fn contribution(&self, weight: f32) -> f32 {
        weight * smoothstep(weight, self.start, self.full)
    }
}

pub const PLAINS: Relief = Relief {
    elevation: 112.0,
    scale: 1800.0,
    amplitude: 20.0,
    detail_scale: 520.0,
    detail_amplitude: 4.0,
};
pub const BASIN_SCALE: f32 = 1500.0;
pub const BASIN_DEPTH: f32 = 16.0;
pub const PLAINS_TREES: f32 = 1.0;

pub const DESERT: Relief = Relief {
    elevation: 124.0,
    scale: 2300.0,
    amplitude: 16.0,
    detail_scale: 780.0,
    detail_amplitude: 3.0,
};
pub const DUNES: Fade = Fade {
    start: 0.12,
    full: 0.88,
};
pub const DUNE_WAVELENGTH: f32 = 84.0;
pub const DUNE_HEIGHT: f32 = 22.0;
pub const DUNE_CREST: f32 = 0.68;
pub const MESA: Fade = Fade {
    start: 0.50,
    full: 0.95,
};
pub const MESA_REGION: f32 = 2600.0;
pub const MESA_GAIN: f32 = 1.0;
pub const MESA_ROCK_HEIGHT: f32 = 6.0;

pub const STEPPE_RELIEF: Relief = Relief {
    elevation: 114.0,
    scale: 1700.0,
    amplitude: 14.0,
    detail_scale: 460.0,
    detail_amplitude: 3.0,
};
pub const STEPPE_SWALE_SCALE: f32 = 680.0;
pub const STEPPE_SWALE_DEPTH: f32 = 6.0;

pub const KARST: Relief = Relief {
    elevation: 140.0,
    scale: 2000.0,
    amplitude: 15.0,
    detail_scale: 520.0,
    detail_amplitude: 3.0,
};
pub const KARST_RELIEF: Fade = Fade {
    start: 0.55,
    full: 1.0,
};
pub const KARST_TREES: f32 = 0.04;

pub const ALPINE: Relief = Relief {
    elevation: 910.0,
    scale: 2600.0,
    amplitude: 420.0,
    detail_scale: 740.0,
    detail_amplitude: 410.0,
};
pub const VALLEYS: Fade = Fade {
    start: 0.10,
    full: 0.96,
};
pub const VALLEY_SCALE: f32 = 3200.0;
pub const ICE_COVER: Fade = Fade {
    start: 0.32,
    full: 0.86,
};

pub const VOLCANIC: Relief = Relief {
    elevation: 420.0,
    scale: 2300.0,
    amplitude: 152.0,
    detail_scale: 720.0,
    detail_amplitude: 70.0,
};
pub const CONES: Fade = Fade {
    start: 0.50,
    full: 0.98,
};
pub const VOLCANO_CELL: f32 = 2200.0;
// 相邻火山共用山麓，半径不超过格宽，检查周围九格即可。
pub const CONE_RADIUS: (f32, f32) = (1550.0, 2100.0);
pub const CONE_HEIGHT: (f32, f32) = (990.0, 1460.0);
pub const CRATER_DEPTH_RATIO: f32 = 0.34;

// 中间地貌的波长与相对高差。权重接近纯群系时自然退去。
pub const STEPPE: (f32, f32) = (360.0, 9.0);
pub const FOOTHILLS: (f32, f32) = (680.0, 26.0);
pub const LIMESTONE_HILLS: (f32, f32) = (330.0, 14.0);
pub const ASH_SLOPES: (f32, f32) = (470.0, 16.0);
pub const STEPPE_TREES: f32 = 0.12;
pub const WOODLAND_SCALE: f32 = 390.0;
pub const MEADOW_SCALE: f32 = 95.0;
