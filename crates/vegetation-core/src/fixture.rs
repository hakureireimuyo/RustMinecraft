//! 供植被工位、核心单测与游戏集成测试共同使用的固定花田。
use super::*;

impl PlantSource {
    /// 验收夹具：种子 42、中心 (1024,1024)、半径 240/130、旋转 37°、密度 0.75。
    pub fn fixture(seed: u32) -> Self {
        let feature = fixture_feature(seed);
        let support = SupportProfile::with_ground(GroundProfile::slanted(
            [1024.0, 1024.0],
            120.0,
            0.035,
            -0.020,
        ))
        .with_island(IslandProfile {
            center: [1060.0, 1040.0],
            radii: [70.0, 45.0],
            rotation_deg: -18.0,
            top_y: 300.0,
            thickness: 12.0,
        });
        Self::empty(seed)
            .with_support(support)
            .add_feature(feature)
            .add_mask(ExclusionMask::new(
                MaskKind::Road,
                MaskShape::Segment {
                    a: [880.0, 900.0],
                    b: [1180.0, 1000.0],
                    half_width: 5.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Water,
                MaskShape::Ellipse {
                    center: [1110.0, 1070.0],
                    radii: [45.0, 30.0],
                    rotation_deg: 0.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Rock,
                MaskShape::Ellipse {
                    center: [940.0, 1085.0],
                    radii: [32.0, 26.0],
                    rotation_deg: 0.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Canopy,
                MaskShape::Ellipse {
                    center: [1020.0, 920.0],
                    radii: [60.0, 45.0],
                    rotation_deg: 0.0,
                },
                0.08,
            ))
    }
}

/// 测试夹具使用的主花田描述。
pub fn fixture_feature(seed: u32) -> FeatureDescriptor {
    FeatureDescriptor::new(
        FeatureKey::new(
            VEGETATION_VERSION,
            seed,
            Species::Lavender,
            2,
            2,
            0,
            SurfaceKind::Ground,
        ),
        [1024.0, 1024.0],
        [240.0, 130.0],
        37.0,
        0.75,
    )
}
