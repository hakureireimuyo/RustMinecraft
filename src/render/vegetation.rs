//! 妞嶈 LOD 閫夋嫨銆佺ǔ瀹氭娊绋€鍜岀粯鍒舵壒娆¤鍒掞紙绾?CPU锛夈€?
//!
//! 绋冲畾 ID 鍙喅瀹氫唬鐞嗕唬琛ㄤ笌椋庢憜鐩镐綅锛涙壒娆￠敭鍙喅瀹氭彁浜ら『搴忥紝鍥犳杈撳叆椤哄簭銆佸垎鍧?
//! 鍜岀嚎绋嬫暟涓嶄細鏀瑰彉鐢婚潰銆傝繙鏅鐩栨。涓嶄骇鐢熷疄渚嬬紦鍐层€?

use std::collections::BTreeMap;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::gpu::GpuContext;
use crate::render::{Renderer, VegetationDraw};
use crate::world::vegetation::{
    PlantInstance, Species, VegetationSummary, WorldRect,
};

pub const SINGLE_MAX_DISTANCE: f32 = 64.0;
pub const CROSS_MAX_DISTANCE: f32 = 160.0;
pub const PROXY_MAX_DISTANCE: f32 = 512.0;
pub const COVERAGE_MAX_DISTANCE: f32 = 2048.0;
pub const MACRO_MAX_DISTANCE: f32 = 8192.0;
pub const PROXY_CELL_BLOCKS: f32 = 8.0;
pub const INSTANCE_STRIDE_BYTES: u64 = 48;

pub fn view_radii(distance: i32, far: f32, visibility: f32) -> (f32, f32) {
    let detail = (distance as f32).min(PROXY_MAX_DISTANCE).min(visibility + 16.0);
    let summary = far.clamp(COVERAGE_MAX_DISTANCE, MACRO_MAX_DISTANCE).min(visibility + 256.0);
    (detail, summary)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VegetationLod {
    Single,
    CrossQuad,
    ClusterProxy,
    Coverage,
    MacroColor,
}

impl VegetationLod {
    pub fn gpu_kind(self) -> f32 {
        match self {
            Self::Single => 0.0,
            Self::CrossQuad => 1.0,
            Self::ClusterProxy => 2.0,
            Self::Coverage => 3.0,
            Self::MacroColor => 4.0,
        }
    }

    pub fn vertices(self) -> u32 {
        if self == Self::Single { 6 } else { 12 }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PlantGpu {
    pub position: [f32; 4],
    pub color: [f32; 4],
    pub motion: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VegetationDrawRange {
    pub start: u32,
    pub count: u32,
    pub vertices: u32,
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
    /// 浠ｇ悊姹囨€荤殑浠ｈ〃妞嶆牚鏁帮紱鍗曟牚/浜ゅ弶闈㈢墖涓?1銆?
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

    pub fn pack_gpu(&self) -> (Vec<PlantGpu>, Vec<VegetationDrawRange>) {
        let mut gpu = Vec::with_capacity(self.instance_count);
        let mut draws = Vec::with_capacity(self.batches.len());
        for batch in &self.batches {
            let start = gpu.len() as u32;
            for instance in &batch.instances {
                gpu.push(PlantGpu {
                    position: [
                        instance.position[0],
                        instance.position[1],
                        instance.position[2],
                        instance.height,
                    ],
                    color: [
                        instance.color[0],
                        instance.color[1],
                        instance.color[2],
                        instance.scale,
                    ],
                    motion: [
                        instance.yaw,
                        instance.wind_phase,
                        batch.key.lod.gpu_kind(),
                        f32::from(instance.represented),
                    ],
                });
            }
            draws.push(VegetationDrawRange {
                start,
                count: (gpu.len() as u32).saturating_sub(start),
                vertices: batch.key.lod.vertices(),
            });
        }
        (gpu, draws)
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

/// 淇濆畧鍖呭洿鐩掞細鍖呭惈鑺卞啝鍗婂緞銆佹渶楂樼偣鍜岄鎽嗕綑閲忋€?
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
    ground_y: impl Fn(f32, f32) -> Option<f32>,
) -> VegetationPlan {
    let mut batches: BTreeMap<VegetationBatchKey, Vec<PlantDrawInstance>> = BTreeMap::new();
    let mut proxy_cells: BTreeMap<(Species, i32, i32), (PlantDrawInstance, u16, f32, [f32; 3])> =
        BTreeMap::new();

    for instance in instances {
        let x = instance.position[0];
        let z = instance.position[1];
        let Some(base_y) = ground_y(x, z) else {
            continue;
        };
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
                instance.key.species,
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
    for ((species, _, _), (mut draw, count, height_sum, color_sum)) in proxy_cells {
        let count = count.max(1);
        draw.represented = count;
        draw.height = height_sum / f32::from(count);
        for channel in 0..3 {
            draw.color[channel] = color_sum[channel] / f32::from(count);
        }
        let key = VegetationBatchKey {
            lod: VegetationLod::ClusterProxy,
            species,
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

impl Renderer {
    pub fn update_vegetation(&mut self, gpu: &GpuContext, plan: &VegetationPlan) {
        let (instances, ranges) = plan.pack_gpu();
        self.vegetation_instances = plan.instance_count;
        self.vegetation_upload_bytes = plan.upload_bytes() as usize;
        self.vegetation_coverage_tiles = plan.coverage_tiles.len();
        self.vegetation_macro_tiles = plan.macro_tiles;
        self.vegetation_draws.clear();
        if instances.is_empty() {
            return;
        }
        if instances.len() > self.vegetation_capacity {
            self.vegetation_capacity = instances.len().next_power_of_two().max(64);
            self.vegetation_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vegetation-instances"),
                size: (self.vegetation_capacity * std::mem::size_of::<PlantGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.vegetation_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vegetation-instances-bind-group"),
                layout: &self.pipelines.vegetation_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.vegetation_buffer.as_entire_binding(),
                }],
            });
        }
        gpu.queue.write_buffer(
            &self.vegetation_buffer,
            0,
            bytemuck::cast_slice(&instances),
        );
        self.vegetation_draws = ranges
            .into_iter()
            .map(|range| VegetationDraw {
                start: range.start,
                count: range.count,
                vertices: range.vertices,
            })
            .collect();
    }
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
        let plan = plan_view(Vec3::ZERO, instances.iter(), [], |_, _| Some(0.0));
        assert_eq!(plan.batches.len(), 3);
        assert_eq!(plan.batches[0].key.lod, VegetationLod::Single);
        assert_eq!(plan.batches[1].key.lod, VegetationLod::CrossQuad);
        assert_eq!(plan.batches[2].key.lod, VegetationLod::ClusterProxy);
        assert_eq!(plan.instance_count, 3);
        assert!(plan.upload_bytes() > 0);

        let far = [instance(600.0, 0.0, 0)];
        let plan = plan_view(Vec3::ZERO, far.iter(), [], |_, _| Some(0.0));
        assert!(plan.batches.is_empty());
        assert_eq!(plan.upload_bytes(), 0);
        assert_eq!(plan.coverage_instance_bytes(), 0);
    }

    #[test]
    fn proxy_decimation_is_independent_of_input_order() {
        let mut items: Vec<_> = (0..4)
            .map(|slot| instance(300.0 + slot as f32, 300.0, slot))
            .collect();
        let forward = plan_view(Vec3::ZERO, items.iter(), [], |_, _| Some(0.0));
        items.reverse();
        let reverse = plan_view(Vec3::ZERO, items.iter(), [], |_, _| Some(0.0));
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
            |_, _| Some(0.0),
        );
        assert_eq!(plan.coverage_tiles.len(), 1);
        assert_eq!(plan.macro_tiles, 1);
        assert!(plan.batches.is_empty());
        assert_eq!(plan.coverage_instance_bytes(), 0);
    }
}

