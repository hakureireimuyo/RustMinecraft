//! 近景云团的确定性目录与按 LOD 展开的粗方块。

use glam::{Vec2, Vec3};

use super::{
    CLOUD_BASE, CLUSTER_CELL_SIZE, CLUSTER_GRID, CLUSTER_LOD_DETAIL_DOWN_PX,
    CLUSTER_LOD_DETAIL_UP_PX, CLUSTER_LOD_MERGED_DOWN_PX, CLUSTER_LOD_MERGED_UP_PX, CloudBlock,
    CloudCluster, ClusterKind, ClusterLod,
};
use crate::render::sky::Weather;

fn mix32(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

fn unit(seed: u32, salt: u32) -> f32 {
    let mixed = mix32(seed ^ salt.wrapping_mul(0x9e37_79b9));
    (mixed >> 8) as f32 / 16_777_216.0
}

fn site_value(world_seed: u32, cell: u32, salt: u32) -> f32 {
    let mixed = mix32(world_seed ^ cell.wrapping_mul(0x85eb_ca6b) ^ salt.wrapping_mul(0xc2b2_ae35));
    (mixed >> 8) as f32 / 16_777_216.0
}

/// 近景只接收低层与中层云量；高层卷云交给天空盒的二维远景绘制。
pub(super) fn near_coverage(weather: &Weather) -> f32 {
    weather.clouds[0]
        .coverage
        .max(weather.clouds[1].coverage)
        .clamp(0.0, 1.0)
}

/// 世界空间是周期性的；风移只平移实例，不改变目录身份，LOD 滞回因此可以跨帧记忆。
pub(super) fn generate_clusters(weather: &Weather, world_seed: u32) -> Vec<CloudCluster> {
    let cover = near_coverage(weather);
    if cover <= 0.02 {
        return Vec::new();
    }

    let local = weather.cloud_environment;
    // 低对流空气只保留接近地面的平缓云团；对流达到 0.46 后塔体随潜势迅速长大。
    // 这里不用线性斜率，否则自然温带正午的弱对流几乎永远看不见垂直结构。
    let convection = ((local[1] - 0.10) / 0.36).clamp(0.0, 1.0).powf(1.40);
    let tower_share = (convection * (0.28 + 0.72 * cover)).clamp(0.0, 0.92);
    let acceptance = cover.powf(1.25) * (0.30 + 0.24 * local[3].clamp(0.0, 1.0));
    let seed = mix32(world_seed ^ 0x51e7_1a3d);
    let mut clusters = Vec::new();

    for rz in 0..CLUSTER_GRID {
        for rx in 0..CLUSTER_GRID {
            let cell = rz as u32 * CLUSTER_GRID as u32 + rx as u32;
            if site_value(seed, cell, 1) >= acceptance {
                continue;
            }

            let jitter_x = site_value(seed, cell, 2);
            let jitter_z = site_value(seed, cell, 3);
            let center = Vec2::new(
                (rx as f32 + 0.14 + 0.72 * jitter_x) * CLUSTER_CELL_SIZE,
                (rz as f32 + 0.14 + 0.72 * jitter_z) * CLUSTER_CELL_SIZE,
            );
            let kind = if site_value(seed, cell, 4) < tower_share {
                ClusterKind::Tower
            } else {
                ClusterKind::Bank
            };
            let shape_seed = mix32(seed ^ cell.wrapping_mul(0x27d4_eb2d) ^ 0xa511_e9b3);

            // 每格最多一个云团；边长 2 km 的格网让主团直径达到 1～2.8 km，
            // 相邻云团可以自然重叠成更庞大的云系，而不需要再用小方块补细节。
            let (half_extent, rise, density) = match kind {
                ClusterKind::Tower => {
                    let fx = 560.0 + 520.0 * unit(shape_seed, 11);
                    let aspect = 0.72 + 0.34 * unit(shape_seed, 12);
                    let rise = 300.0 + 300.0 * unit(shape_seed, 13) + 300.0 * convection;
                    let density = 0.84 + 0.10 * unit(shape_seed, 14);
                    (Vec2::new(fx, fx * aspect), rise, density)
                }
                ClusterKind::Bank => {
                    let fx = 780.0 + 620.0 * unit(shape_seed, 21);
                    let aspect = 0.58 + 0.38 * unit(shape_seed, 22);
                    let rise =
                        120.0 + 130.0 * unit(shape_seed, 23) + 70.0 * local[3].clamp(0.0, 1.0);
                    let density = 0.80 + 0.12 * unit(shape_seed, 24);
                    (Vec2::new(fx, fx * aspect), rise, density)
                }
            };
            let lean = Vec2::new(
                (unit(shape_seed, 31) - 0.5) * 0.75,
                (unit(shape_seed, 32) - 0.5) * 0.75,
            );
            let apparent_radius = half_extent.length();
            clusters.push(CloudCluster {
                center,
                base_y: CLOUD_BASE + 48.0 * unit(shape_seed, 35),
                half_extent,
                rise,
                apparent_radius,
                kind,
                density,
                tone: unit(shape_seed, 36),
                lean,
                shape_seed,
            });
        }
    }
    clusters
}

/// 按屏幕投影半径选档，并为已在细档的云团保留一段降档滞后。
pub(super) fn select_lod(
    apparent_radius: f32,
    distance: f32,
    focal_px: f32,
    previous: Option<ClusterLod>,
) -> ClusterLod {
    let projected = apparent_radius * focal_px.max(1.0) / distance.max(1.0);
    match previous {
        Some(ClusterLod::Detailed) if projected >= CLUSTER_LOD_DETAIL_DOWN_PX => {
            return ClusterLod::Detailed;
        }
        Some(ClusterLod::Merged)
            if (CLUSTER_LOD_MERGED_DOWN_PX..CLUSTER_LOD_DETAIL_UP_PX).contains(&projected) =>
        {
            return ClusterLod::Merged;
        }
        None => {}
        _ => {}
    }
    if projected >= CLUSTER_LOD_DETAIL_UP_PX {
        ClusterLod::Detailed
    } else if projected >= CLUSTER_LOD_MERGED_UP_PX {
        ClusterLod::Merged
    } else {
        ClusterLod::Coarse
    }
}

/// 三档共享同一个云底、云顶和主躯干；降档只合并大块，不把小云换成另一种云。
/// `emit` 收到的中心 y 是绝对世界高度，x/z 相对云团锚点。
pub(super) fn boxes_for(cluster: &CloudCluster, lod: ClusterLod, mut emit: impl FnMut(CloudBlock)) {
    let fx = cluster.half_extent.x;
    let fz = cluster.half_extent.y;
    let h = cluster.rise;
    let lx = cluster.lean.x;
    let lz = cluster.lean.y;
    let base = cluster.base_y;
    let mut push = |x: f32, bottom: f32, z: f32, hx: f32, hy: f32, hz: f32, tone: f32| {
        emit(CloudBlock {
            center: Vec3::new(x, base + bottom + hy, z),
            half: Vec3::new(hx, hy, hz),
            tone: (cluster.tone + tone).fract(),
        });
    };

    match (cluster.kind, lod) {
        (ClusterKind::Tower, ClusterLod::Detailed) => {
            let r = |salt| unit(cluster.shape_seed, salt) - 0.5;
            push(0.0, 0.0, 0.0, 0.82 * fx, 0.14 * h, 0.82 * fz, 0.02);
            push(
                -(0.43 + 0.06 * r(101).abs()) * fx,
                0.12 * h,
                r(102) * 0.24 * fz,
                (0.40 + 0.04 * r(103).abs()) * fx,
                0.18 * h,
                0.48 * fz,
                0.11,
            );
            push(
                (0.42 + 0.06 * r(104).abs()) * fx,
                0.10 * h,
                r(105) * 0.24 * fz,
                (0.39 + 0.06 * r(106).abs()) * fx,
                0.20 * h,
                0.50 * fz,
                0.17,
            );
            push(
                r(107) * 0.28 * fx,
                0.16 * h,
                -(0.38 + 0.06 * r(108).abs()) * fz,
                0.42 * fx,
                0.17 * h,
                0.40 * fz,
                0.23,
            );
            push(
                r(109) * 0.28 * fx,
                0.13 * h,
                (0.38 + 0.06 * r(110).abs()) * fz,
                0.46 * fx,
                0.21 * h,
                0.41 * fz,
                0.29,
            );
            push(
                lx * 0.22 * fx - (0.14 + 0.08 * r(111).abs()) * fx,
                0.29 * h,
                lz * 0.20 * fz - 0.10 * fz,
                (0.31 + 0.04 * r(112).abs()) * fx,
                0.21 * h,
                0.34 * fz,
                0.37,
            );
            push(
                lx * 0.28 * fx + (0.14 + 0.06 * r(113).abs()) * fx,
                0.31 * h,
                lz * 0.22 * fz + 0.10 * fz,
                (0.32 + 0.04 * r(114).abs()) * fx,
                0.23 * h,
                0.35 * fz,
                0.43,
            );
            push(
                lx * 0.46 * fx + r(115) * 0.12 * fx,
                0.44 * h,
                lz * 0.42 * fz + r(116) * 0.10 * fz,
                (0.39 + 0.05 * r(117).abs()) * fx,
                0.23 * h,
                0.41 * fz,
                0.51,
            );
            push(
                lx * 0.68 * fx + r(118) * 0.14 * fx,
                0.68 * h,
                lz * 0.62 * fz + r(119) * 0.14 * fz,
                (0.25 + 0.03 * r(120).abs()) * fx,
                0.16 * h,
                0.28 * fz,
                0.61,
            );
        }
        (ClusterKind::Tower, ClusterLod::Merged) => {
            push(0.0, 0.0, 0.0, 0.86 * fx, 0.16 * h, 0.86 * fz, 0.03);
            push(
                -0.34 * fx + lx * 0.08 * fx,
                0.13 * h,
                -0.08 * fz,
                0.50 * fx,
                0.21 * h,
                0.54 * fz,
                0.16,
            );
            push(
                0.34 * fx + lx * 0.08 * fx,
                0.15 * h,
                0.08 * fz,
                0.52 * fx,
                0.23 * h,
                0.54 * fz,
                0.25,
            );
            push(
                lx * 0.34 * fx,
                0.37 * h,
                lz * 0.30 * fz,
                0.45 * fx,
                0.27 * h,
                0.46 * fz,
                0.44,
            );
            push(
                lx * 0.60 * fx,
                0.68 * h,
                lz * 0.55 * fz,
                0.28 * fx,
                0.16 * h,
                0.29 * fz,
                0.58,
            );
        }
        (ClusterKind::Tower, ClusterLod::Coarse) => {
            push(0.0, 0.0, 0.0, 0.95 * fx, 0.19 * h, 0.95 * fz, 0.05);
            push(
                lx * 0.28 * fx,
                0.22 * h,
                lz * 0.28 * fz,
                0.52 * fx,
                0.38 * h,
                0.53 * fz,
                0.31,
            );
            push(
                lx * 0.58 * fx,
                0.62 * h,
                lz * 0.52 * fz,
                0.27 * fx,
                0.19 * h,
                0.29 * fz,
                0.55,
            );
        }
        (ClusterKind::Bank, ClusterLod::Detailed) => {
            push(0.0, 0.0, 0.0, 0.78 * fx, 0.38 * h, 0.58 * fz, 0.04);
            push(
                -0.47 * fx + lx * 0.10 * fx,
                0.02 * h,
                -0.04 * fz,
                0.42 * fx,
                0.32 * h,
                0.44 * fz,
                0.13,
            );
            push(
                0.46 * fx + lx * 0.12 * fx,
                0.04 * h,
                0.08 * fz,
                0.42 * fx,
                0.34 * h,
                0.43 * fz,
                0.21,
            );
            push(
                -0.12 * fx,
                0.06 * h,
                -0.38 * fz,
                0.50 * fx,
                0.24 * h,
                0.42 * fz,
                0.29,
            );
            push(
                0.13 * fx,
                0.03 * h,
                0.37 * fz,
                0.50 * fx,
                0.27 * h,
                0.42 * fz,
                0.38,
            );
            push(
                -0.22 * fx + lx * 0.20 * fx,
                0.35 * h,
                0.05 * fz + lz * 0.12 * fz,
                0.34 * fx,
                0.29 * h,
                0.38 * fz,
                0.49,
            );
            push(
                0.24 * fx + lx * 0.20 * fx,
                0.28 * h,
                -0.08 * fz + lz * 0.12 * fz,
                0.31 * fx,
                0.29 * h,
                0.34 * fz,
                0.57,
            );
        }
        (ClusterKind::Bank, ClusterLod::Merged) => {
            push(0.0, 0.0, 0.0, 0.88 * fx, 0.38 * h, 0.65 * fz, 0.05);
            push(
                -0.18 * fx,
                0.02 * h,
                -0.30 * fz,
                0.56 * fx,
                0.29 * h,
                0.46 * fz,
                0.19,
            );
            push(
                0.18 * fx,
                0.03 * h,
                0.30 * fz,
                0.54 * fx,
                0.31 * h,
                0.46 * fz,
                0.29,
            );
            push(
                lx * 0.20 * fx,
                0.35 * h,
                lz * 0.14 * fz,
                0.46 * fx,
                0.32 * h,
                0.42 * fz,
                0.49,
            );
        }
        (ClusterKind::Bank, ClusterLod::Coarse) => {
            push(0.0, 0.0, 0.0, 0.96 * fx, 0.42 * h, 0.78 * fz, 0.07);
            push(
                lx * 0.18 * fx,
                0.38 * h,
                lz * 0.12 * fz,
                0.56 * fx,
                0.31 * h,
                0.46 * fz,
                0.46,
            );
        }
    }
}
