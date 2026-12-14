//! 植被 LOD 选择、稳定抽稀和绘制批次规划（纯 CPU）。
//!
//! 稳定 ID 只决定代理代表与风摆相位；批次键只决定提交顺序，因此输入顺序、分块
//! 和线程数不会改变画面。远景覆盖档不产生实例缓冲。

use std::collections::BTreeMap;

use glam::Vec3;

use crate::world::vegetation::{
    PlantInstance, Species, VegetationSummary, WorldRect,
};

pub const SINGLE_MAX_DISTANCE: f32 = 64.0;
pub const CROSS_MAX_DISTANCE: f32 = 160.0;
pub const PROXY_MAX_DISTANCE: f32 = 512.0;
pub const COVERAGE_MAX_DISTANCE: f32 = 2048.0;
pub const MACRO_MAX_DISTANCE: f32 = 8192.0;
pub const PROXY_CELL_BLOCKS: f32 = 8.0;
pub const INSTANCE_STRIDE_BYTES: u64 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VegetationLod {
    Single,
    CrossQuad,
    ClusterProxy,
    Coverage,
    MacroColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VegetationBatchKey {
    pub lod: VegetationLod,
    pub species: Species,
    pub variant: u8,
    pub material: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantDrawInstance {
    pub stable_id: u64,
    pub position: [f32; 3],
    pub height: f32,
    pub yaw: f32,
    pub scale: f32,
    pub color: [f32; 3],
    pub wind_phase: f32,
    /// 代理汇总的代表植株数；单株/交叉面片为 1。
    pub represented: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VegetationBatch {
    pub key: VegetationBatchKey,
    pub instances: Vec<PlantDrawInstance>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CoverageTile {
    pub bounds: WorldRect,
    pub coverage: f32,
    pub mean_height: f32,
    pub height_variance: f32,
    pub mean_color: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VegetationPlan {
    pub batches: Vec<VegetationBatch>,
    pub coverage_tiles: Vec<CoverageTile>,
    pub macro_tiles: usize,
    pub instance_count: usize,
    pub proxy_count: usize,
    pub represented_proxies: usize,
}

impl VegetationPlan {
    pub fn upload_bytes(&self) -> u64 {
        self.batches
            .iter()
            .map(|batch| batch.instances.len() as u64 * INSTANCE_STRIDE_BYTES)
            .sum()
    }

    pub fn draw_count(&self) -> usize {
        self.batches.len()
    }

    pub fn coverage_instance_bytes(&self) -> u64 {
        0
    }
}

pub fn lod_for_distance(distance: f32) -> Option<VegetationLod> {
    if distance <= SINGLE_MAX_DISTANCE {
        Some(VegetationLod::Single)
    } else if distance <= CROSS_MAX_DISTANCE {
        Some(VegetationLod::CrossQuad)
    } else if distance <= PROXY_MAX_DISTANCE {
        Some(VegetationLod::ClusterProxy)
    } else if distance <= COVERAGE_MAX_DISTANCE {
        Some(VegetationLod::Coverage)
    } else if distance <= MACRO_MAX_DISTANCE {
        Some(VegetationLod::MacroColor)
    } else {
        None
    }
}

/// 保守包围盒：包含花冠半径、最高点和风摆余量。
pub fn plant_bounds(instance: &PlantInstance, base_y: f32) -> (Vec3, Vec3) {
    let radius = 0.28 + 0.16 * instance.scale;
    let sway = 0.12 * instance.height;
    let x = instance.position[0];
    let z = instance.position[1];
    (
        Vec3::new(x - radius, base_y, z - radius),
        Vec3::new(x + radius, base_y + instance.height + sway, z + radius),
    )
}

pub fn plan_view<'a>(
    eye: Vec3,
    instances: impl IntoIterator<Item = &'a PlantInstance>,
    summaries: impl IntoIterator<Item = &'a VegetationSummary>,
    ground_y: impl Fn(f32, f32) -> f32,
) -> VegetationPlan {
    let mut batches: BTreeMap<VegetationBatchKey, Vec<PlantDrawInstance>> = BTreeMap::new();
    let mut proxy_cells: BTreeMap<(i32, i32), (PlantDrawInstance, u16, f32, [f32; 3])> =
        BTreeMap::new();

    for instance in instances {
        let x = instance.position[0];
        let z = instance.position[1];
        let base_y = ground_y(x, z);
        let (min, max) = plant_bounds(instance, base_y);
        let center = (min + max) * 0.5;
        let distance = center.distance(eye);
        let order = instance.key;
        let stable_id = order.stable_id();
        let Some(lod) = lod_for_distance(distance) else {
            continue;
        };
        if matches!(lod, VegetationLod::Coverage | VegetationLod::MacroColor) {
            continue;
        }
        let draw = PlantDrawInstance {
            stable_id,
            position: [x, base_y, z],
            height: instance.height,
            yaw: instance.yaw,
            scale: instance.scale,
            color: instance.color,
            wind_phase: instance.wind_phase,
            represented: 1,
        };
        if lod == VegetationLod::ClusterProxy {
            let cell = (
                (x / PROXY_CELL_BLOCKS).floor() as i32,
                (z / PROXY_CELL_BLOCKS).floor() as i32,
            );
            let entry = proxy_cells.entry(cell).or_insert_with(|| {
                (draw, 0, 0.0, [0.0; 3])
            });
            entry.1 = entry.1.saturating_add(1);
            entry.2 += draw.height;
            for channel in 0..3 {
                entry.3[channel] += draw.color[channel];
            }
            if stable_id < entry.0.stable_id {
                let count = entry.1;
                let height_sum = entry.2;
                let color_sum = entry.3;
                entry.0 = draw;
                entry.0.represented = count;
                entry.1 = count;
                entry.2 = height_sum;
                entry.3 = color_sum;
            }
            continue;
        }
        let key = VegetationBatchKey {
            lod,
            species: instance.key.species,
            variant: instance.variant,
            material: 0,
        };
        batches.entry(key).or_default().push(draw);
    }

    for (key, instances) in batches.iter_mut() {
        if matches!(
            key.lod,
            VegetationLod::Single | VegetationLod::CrossQuad
        ) {
            instances.sort_by_key(|instance| instance.stable_id);
        }
    }

    let mut proxy_batches: BTreeMap<VegetationBatchKey, Vec<PlantDrawInstance>> = BTreeMap::new();
    for (_, (mut draw, count, height_sum, color_sum)) in proxy_cells {
        let count = count.max(1);
        draw.represented = count;
        draw.height = height_sum / f32::from(count);
        for channel in 0..3 {
            draw.color[channel] = color_sum[channel] / f32::from(count);
        }
        let key = VegetationBatchKey {
            lod: VegetationLod::ClusterProxy,
            species: Species::Lavender,
            variant: 0,
            material: 0,
        };
        proxy_batches.entry(key).or_default().push(draw);
    }
    for (key, mut instances) in proxy_batches {
        instances.sort_by_key(|instance| instance.stable_id);
        batches.insert(key, instances);
    }

    let mut batches: Vec<_> = batches
        .into_iter()
        .map(|(key, mut instances)| {
            if matches!(key.lod, VegetationLod::ClusterProxy) {
                instances.sort_by_key(|instance| instance.stable_id);
            }
            VegetationBatch { key, instances }
        })
        .collect();
    batches.sort_by_key(|batch| batch.key);

    let mut plan = VegetationPlan {
        batches,
        ..Default::default()
    };
    for batch in &plan.batches {
        plan.instance_count += batch.instances.len();
        if batch.key.lod == VegetationLod::ClusterProxy {
            plan.proxy_count += batch.instances.len();
            plan.represented_proxies += batch
                .instances
                .iter()
                .map(|instance| usize::from(instance.represented))
                .sum::<usize>();
        }
    }

    for summary in summaries {
        if summary.covered_area <= 0.0 {
            continue;
        }
        let bounds = summary.bounds;
        let dx = eye.x.clamp(bounds.min_x, bounds.max_x) - eye.x;
        let dz = eye.z.clamp(bounds.min_z, bounds.max_z) - eye.z;
        let distance = (dx * dx + dz * dz).sqrt();
        if distance <= COVERAGE_MAX_DISTANCE {
            plan.coverage_tiles.push(CoverageTile {
                bounds,
                coverage: summary.coverage(),
                mean_height: summary.mean_height(),
                height_variance: summary.height_variance(),
                mean_color: summary.mean_color(),
            });
        } else if distance <= MACRO_MAX_DISTANCE {
            plan.macro_tiles += 1;
        }
    }

    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::vegetation::{PlantKey, SurfaceKey};

    fn key(cell_x: i32, slot: u8) -> PlantKey {
        PlantKey {
            version: 1,
            seed: 42,
            species: Species::Lavender,
            surface: SurfaceKey::ground(),
            cell_x,
            cell_z: 0,
            slot,
        }
    }

    fn instance(x: f32, z: f32, slot: u8) -> PlantInstance {
        PlantInstance {
            key: key(x as i32, slot),
            feature: None,
            position: [x, z],
            height: 0.5,
            yaw: 0.3,
            scale: 1.0,
            variant: 1,
            color: [0.45, 0.35, 0.7],
            wind_phase: 1.2,
        }
    }

    fn summary(bounds: WorldRect, covered: f32) -> VegetationSummary {
        VegetationSummary {
            bounds,
            area: bounds.area(),
            covered_area: covered,
            height_moment: covered * 0.5,
            height_square_moment: covered * 0.25,
            color_moment: [covered * 0.4, covered * 0.3, covered * 0.6],
            samples: 1,
            refinements: 0,
            truncated: false,
            error: 0.0,
            feature_keys: Vec::new(),
            instance_requests: 0,
            chunk_requests: 0,
        }
    }

    #[test]
    fn distances_select_stable_lods_and_coverage_keeps_instance_bytes_zero() {
        let instances = [
            instance(10.0, 0.0, 0),
            instance(100.0, 0.0, 0),
            instance(300.0, 0.0, 0),
            instance(600.0, 0.0, 0),
        ];
        let plan = plan_view(Vec3::ZERO, instances.iter(), [], |_, _| 0.0);
        assert_eq!(plan.batches.len(), 3);
        assert_eq!(plan.batches[0].key.lod, VegetationLod::Single);
        assert_eq!(plan.batches[1].key.lod, VegetationLod::CrossQuad);
        assert_eq!(plan.batches[2].key.lod, VegetationLod::ClusterProxy);
        assert_eq!(plan.instance_count, 3);
        assert!(plan.upload_bytes() > 0);

        let far = [instance(600.0, 0.0, 0)];
        let plan = plan_view(Vec3::ZERO, far.iter(), [], |_, _| 0.0);
        assert!(plan.batches.is_empty());
        assert_eq!(plan.upload_bytes(), 0);
        assert_eq!(plan.coverage_instance_bytes(), 0);
    }

    #[test]
    fn proxy_decimation_is_independent_of_input_order() {
        let mut items: Vec<_> = (0..4)
            .map(|slot| instance(300.0 + slot as f32, 300.0, slot))
            .collect();
        let forward = plan_view(Vec3::ZERO, items.iter(), [], |_, _| 0.0);
        items.reverse();
        let reverse = plan_view(Vec3::ZERO, items.iter(), [], |_, _| 0.0);
        assert_eq!(forward, reverse);
        let batch = &forward.batches[0];
        assert_eq!(batch.key.lod, VegetationLod::ClusterProxy);
        assert_eq!(batch.instances.len(), 1);
        assert_eq!(batch.instances[0].represented, 4);
        assert_eq!(
            batch.instances[0].stable_id,
            items
                .iter()
                .map(|instance| instance.key.stable_id())
                .min()
                .unwrap()
        );
    }

    #[test]
    fn plant_bounds_include_crown_top_and_wind_sway() {
        let item = instance(2.0, 3.0, 0);
        let (min, max) = plant_bounds(&item, 10.0);
        assert!(max.x - min.x > 0.5);
        assert!(max.z - min.z > 0.5);
        assert!(min.y <= 10.0);
        assert!(max.y > 10.0 + item.height);
    }

    #[test]
    fn summaries_choose_coverage_or_macro_without_instance_batches() {
        let coverage = summary(WorldRect::new(600.0, 0.0, 1024.0, 400.0), 100.0);
        let macro_tile = summary(WorldRect::new(3000.0, 0.0, 3500.0, 400.0), 100.0);
        let plan = plan_view(
            Vec3::ZERO,
            std::iter::empty(),
            [&coverage, &macro_tile].into_iter(),
            |_, _| 0.0,
        );
        assert_eq!(plan.coverage_tiles.len(), 1);
        assert_eq!(plan.macro_tiles, 1);
        assert!(plan.batches.is_empty());
        assert_eq!(plan.coverage_instance_bytes(), 0);
    }
}
