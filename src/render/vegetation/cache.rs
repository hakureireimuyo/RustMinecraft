use super::*;
use crate::world::World;
use crate::world::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::world::vegetation::scheduler::VEGETATION_INSTANCE_TILE;
use std::sync::Arc;

// Every batch and every proxy cell fits inside one aligned 128-block square.
const SIZE: i32 = PROXY_SPATIAL_CELL_BLOCKS as i32;
const PAGES: i32 = SIZE / VEGETATION_INSTANCE_TILE as i32;
const NX: i32 = SIZE / GENERATION_PAGE_X as i32;
const NZ: i32 = SIZE / GENERATION_PAGE_Z as i32;
const _: () = assert!(NX * NZ <= 64 && SIZE % VEGETATION_INSTANCE_TILE as i32 == 0);
type Cell = (i32, i32);
type Pages = [Option<Arc<[PlantInstance]>>; (PAGES * PAGES) as usize];

#[derive(Default)]
struct Group {
    pages: Pages,
    loaded: u64,
    dirty: bool,
    eye: Vec3,
    margin: f32,
    centers: Vec<(Vec3, Option<VegetationLod>)>,
    plan: VegetationPlan,
}

// A group cannot cross a distance band until the eye has moved at least
// the smallest distance from one of its plants to a band boundary.
fn margin(distance: f32) -> f32 {
    (distance - SINGLE_MAX_DISTANCE)
        .abs()
        .min((distance - CROSS_MAX_DISTANCE).abs())
        .min((distance - PROXY_MAX_DISTANCE).abs())
}

impl Group {
    fn unchanged(&mut self, eye: Vec3) -> bool {
        if self.eye == eye || self.eye.distance(eye) < self.margin {
            return true;
        }
        let mut remaining = f32::INFINITY;
        for &(center, lod) in &self.centers {
            let distance = center.distance(eye);
            if lod_for_distance(distance) != lod {
                return false;
            }
            remaining = remaining.min(margin(distance));
        }
        self.eye = eye;
        self.margin = remaining;
        true
    }
}

#[derive(Default)]
pub(crate) struct VegetationPlanner {
    cursor: u64,
    last: Option<(Vec3, u64, usize)>,
    groups: BTreeMap<Cell, Group>,
    pub(super) plan: VegetationPlan,
}

impl VegetationPlanner {
    pub(super) fn update(&mut self, world: &World, eye: Vec3) -> Option<bool> {
        let eye = crate::lod::section_eye(eye);
        let state = (
            eye,
            world.vegetation().draw_revision(),
            world.loaded_count(),
        );
        let old_cursor = self.cursor;
        if let Some(changes) = world.published_since(&mut self.cursor) {
            if self.last == Some(state) && old_cursor == self.cursor {
                return None;
            }
            for pos in changes {
                let cell = (pos.x.div_euclid(NX), pos.z.div_euclid(NZ));
                if let Some(group) = self.groups.get_mut(&cell) {
                    group.dirty = true;
                }
            }
        } else {
            for group in self.groups.values_mut() {
                group.dirty = true;
            }
        }
        self.last = Some(state);
        // None is outside the view. A pending page can already have voxel plants.
        static PENDING: std::sync::LazyLock<Arc<[PlantInstance]>> =
            std::sync::LazyLock::new(Arc::default);
        let mut inputs = BTreeMap::<Cell, Pages>::new();
        for (key, page) in world.vegetation().instance_pages() {
            let cell = (key.tile_x.div_euclid(PAGES), key.tile_z.div_euclid(PAGES));
            let index = key.tile_x.rem_euclid(PAGES) + PAGES * key.tile_z.rem_euclid(PAGES);
            inputs.entry(cell).or_default()[index as usize] =
                Some(page.unwrap_or(&PENDING).clone());
        }
        let changed = self.refresh_with_voxels(
            Some(world),
            eye,
            inputs,
            |p| world.slot(p).is_some(),
            |x, z| world.ground_height_at(x, z),
        );
        update_coverage(
            &mut self.plan,
            eye,
            world.vegetation().summaries().map(|(_, s)| s),
        );
        Some(changed)
    }

    #[cfg(test)]
    fn refresh(
        &mut self,
        eye: Vec3,
        inputs: BTreeMap<Cell, Pages>,
        loaded: impl Fn(ChunkPos) -> bool,
        ground: impl Fn(f32, f32) -> Option<f32>,
    ) -> bool {
        self.refresh_with_voxels(None, eye, inputs, loaded, ground)
    }

    fn refresh_with_voxels(
        &mut self,
        world: Option<&World>,
        eye: Vec3,
        inputs: BTreeMap<Cell, Pages>,
        loaded: impl Fn(ChunkPos) -> bool,
        ground: impl Fn(f32, f32) -> Option<f32>,
    ) -> bool {
        let count = self.groups.len();
        self.groups.retain(|cell, _| inputs.contains_key(cell));
        let mut changed = count != self.groups.len();
        for (cell, pages) in inputs {
            // The publication log covers replacements, but unloading has no publication.
            let mut mask = 0u64;
            for z in 0..NZ {
                for x in 0..NX {
                    let page = x * PAGES / NX + PAGES * (z * PAGES / NZ);
                    if pages[page as usize].is_none() {
                        continue;
                    }
                    let pos = ChunkPos::new(cell.0 * NX + x, cell.1 * NZ + z);
                    mask |= u64::from(loaded(pos)) << (z * NX + x);
                }
            }
            if mask == 0 {
                changed |= self.groups.remove(&cell).is_some();
                continue;
            }
            let group = self.groups.entry(cell).or_default();
            let same_pages = group.pages.iter().zip(&pages).all(|(a, b)| match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            });
            if !group.dirty && group.loaded == mask && same_pages && group.unchanged(eye) {
                continue;
            }
            group.dirty = false;
            group.loaded = mask;
            group.pages = pages;
            group.centers.clear();
            group.eye = eye;
            group.margin = f32::INFINITY;
            let mut voxels = Vec::new();
            let mut known = 0u64;
            if let Some(world) = world {
                let seed = world.vegetation().identity().seed;
                let mut bits = mask;
                while bits != 0 {
                    let bit = bits.trailing_zeros() as i32;
                    bits &= bits - 1;
                    let pos = ChunkPos::new(cell.0 * NX + bit % NX, cell.1 * NZ + bit / NX);
                    if let Some(plants) = world.slot(pos).and_then(|s| s.surface().plants()) {
                        known |= 1 << bit;
                        voxels.extend(
                            plants
                                .iter()
                                .map(|&p| PlantInstance::from_voxel(seed, pos, p)),
                        );
                    }
                }
            }
            let candidates = group
                .pages
                .iter()
                .flatten()
                .flat_map(|page| page.iter())
                .filter_map(|p| {
                    let [x, z] = p.position;
                    let pos = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
                    let bit = pos.z.rem_euclid(NZ) * NX + pos.x.rem_euclid(NX);
                    if known & (1 << bit) != 0 {
                        return None;
                    }
                    Some((p, ground(x, z)?))
                });
            let placed = voxels.iter().map(|p| (p, f32::from(p.key.surface.top_y)));
            group.plan = plan_instances(eye, candidates.chain(placed), |center, lod| {
                group.margin = group.margin.min(margin(center.distance(eye)));
                group.centers.push((center, lod));
            });
            changed = true;
        }
        if changed {
            self.plan = VegetationPlan::default();
            for group in self.groups.values() {
                self.plan.instance_count += group.plan.instance_count;
                self.plan.proxy_count += group.plan.proxy_count;
                self.plan.represented_proxies += group.plan.represented_proxies;
                self.plan.batches.extend(group.plan.batches.iter().cloned());
            }
            self.plan.batches.sort_unstable_by_key(|batch| {
                let [x, _, z] = batch.instances[0].position;
                (batch.key, spatial_cell(batch.key.lod, x, z))
            });
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::vegetation::tests::instance;

    fn field(step: i32) -> BTreeMap<Cell, Pages> {
        let mut inputs = BTreeMap::<Cell, Pages>::new();
        for x in -8i32..8 {
            for z in -8i32..8 {
                let mut page = Vec::new();
                for dx in (0..64).step_by(step as usize) {
                    for dz in (0..64).step_by(step as usize) {
                        let mut plant =
                            instance((64 * x + dx) as f32 + 0.25, (64 * z + dz) as f32 + 0.5, 0);
                        plant.key.cell_z = 64 * z + dz;
                        plant.variant = dx as u8 % 3;
                        page.push(plant);
                    }
                }
                let pages = inputs
                    .entry((x.div_euclid(2), z.div_euclid(2)))
                    .or_default();
                pages[(x.rem_euclid(2) + 2 * z.rem_euclid(2)) as usize] = Some(page.into());
            }
        }
        inputs
    }

    #[test]
    fn voxel_plants_override_late_candidates_and_refresh_without_motion() {
        use crate::world::{
            MapKind, block,
            terrain::{Biome, TerrainConfig},
            vegetation::WorldXZ,
        };
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("plant-render-{}", getrandom::u64().unwrap()));
        let config = TerrainConfig::from_seed(42)
            .with_height(1024)
            .with_biome(Some(Biome::Steppe));
        let (mut world, _) = World::open_saved(&dir, config, MapKind::GenerationLod).unwrap();
        let pos = ChunkPos::new(-1, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        world.stream(pos, 0, 0, 16, 16, deadline);
        let plant = world.slot(pos).unwrap().surface().plants().unwrap()[0];
        let point = [
            i32::from(plant.x) - 16,
            i32::from(plant.y),
            i32::from(plant.z),
        ];
        let eye = Vec3::new(
            point[0] as f32 + 0.5,
            point[1] as f32,
            point[2] as f32 + 0.5,
        );
        world
            .vegetation_mut()
            .set_view(WorldXZ::new(eye.x, eye.z), 0., 0.);
        let mut cache = VegetationPlanner::default();
        let at_point = |cache: &VegetationPlanner| {
            cache
                .plan
                .batches
                .iter()
                .flat_map(|b| {
                    b.instances.iter().filter_map(move |p| {
                        (Vec3::from(p.position).floor().as_ivec3().to_array() == point)
                            .then_some(b.key.species)
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(cache.update(&world, eye), Some(true));
        assert_eq!(at_point(&cache).len(), 1);
        world.set_block(point, block::AIR).unwrap();
        assert_eq!(cache.update(&world, eye), Some(true));
        assert!(at_point(&cache).is_empty());
        while world.vegetation().pending_count() > 0 {
            assert!(Instant::now() < deadline);
            world.vegetation_mut().advance(deadline);
            std::thread::yield_now();
        }
        assert!(
            world
                .vegetation()
                .published_instances()
                .flat_map(|(_, page)| page)
                .any(|p| { p.position.map(|v| v.floor() as i32) == [point[0], point[2]] })
        );
        cache.update(&world, eye);
        assert!(at_point(&cache).is_empty());
        world.set_block(point, block::LAVENDER).unwrap();
        assert_eq!(cache.update(&world, eye), Some(true));
        assert_eq!(at_point(&cache), [Species::Lavender]);
        assert_eq!(cache.update(&world, eye), None);
        drop(world);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn section_cache_wakes_on_vertical_motion_and_publication_without_a_timer() {
        let mut world = World::new(42);
        let mut cache = VegetationPlanner::default();
        assert_eq!(cache.update(&world, Vec3::ZERO), Some(false));
        for i in 0..160 {
            assert_eq!(cache.update(&world, Vec3::splat(i as f32 / 10.)), None);
        }
        let eye = Vec3::new(1., 16., 1.);
        assert_eq!(cache.update(&world, eye), Some(false));
        assert_eq!(cache.update(&world, eye), None);
        world.vegetation_mut().set_exact_page_ready(0, 0, false);
        assert_eq!(cache.update(&world, eye), Some(false));
        assert_eq!(cache.update(&World::new(42), eye), Some(false));
    }

    #[test]
    fn cached_groups_match_full_plan_during_motion_and_terrain_changes() {
        let mut inputs = field(31);
        let mut cache = VegetationPlanner::default();
        for x in [0., 0.1, 64.25, -160., 512., -512., 0.] {
            let eye = Vec3::new(x, 0., 0.);
            cache.refresh(eye, inputs.clone(), |_| true, |_, _| Some(0.));
            let expected = plan_view(
                eye,
                inputs
                    .values()
                    .flatten()
                    .flatten()
                    .flat_map(|page| page.iter()),
                [],
                |_, _| Some(0.),
            );
            assert_eq!(cache.plan, expected);
            assert!(!cache.refresh(
                eye,
                inputs.clone(),
                |_| true,
                |_, _| panic!("unexpected lookup")
            ));
        }
        inputs.retain(|key, _| *key == (0, 0));
        assert!(cache.refresh(Vec3::ZERO, inputs.clone(), |_| true, |_, _| Some(0.)));
        inputs.get_mut(&(0, 0)).unwrap()[0] = Some(vec![instance(1., 2., 1)].into());
        assert!(cache.refresh(Vec3::ZERO, inputs.clone(), |_| true, |_, _| Some(0.)));
        assert!(
            cache
                .plan
                .batches
                .iter()
                .flat_map(|b| &b.instances)
                .any(|i| i.position == [1., 0., 2.])
        );
        cache.groups.get_mut(&(0, 0)).unwrap().dirty = true;
        assert!(cache.refresh(Vec3::ZERO, inputs.clone(), |_| true, |_, _| Some(3.)));
        assert!(
            cache
                .plan
                .batches
                .iter()
                .flat_map(|b| &b.instances)
                .all(|i| i.position[1] == 3.)
        );
        assert!(cache.refresh(Vec3::ZERO, inputs.clone(), |_| false, |_, _| None));
        assert_eq!(cache.plan.instance_count, 0);
        assert!(cache.refresh(Vec3::ZERO, inputs, |_| true, |_, _| Some(0.)));
        assert!(cache.plan.instance_count > 0);
        assert!(cache.refresh(Vec3::ZERO, BTreeMap::new(), |_| false, |_, _| None));
        assert!(cache.plan.batches.is_empty());
    }

    #[test]
    #[ignore = "CPU comparison for moving through dense vegetation"]
    fn compare_vegetation_motion() {
        use std::time::{Duration, Instant};
        let inputs = field(4);
        let mut cache = VegetationPlanner::default();
        let mut full = Duration::ZERO;
        let mut cached = Duration::ZERO;
        for i in 0..60 {
            let eye = Vec3::new(i as f32 * 0.1, 0., 0.);
            let start = Instant::now();
            let expected = plan_view(
                eye,
                inputs
                    .values()
                    .flatten()
                    .flatten()
                    .flat_map(|page| page.iter()),
                [],
                |_, _| Some(0.),
            );
            full += start.elapsed();
            let start = Instant::now();
            cache.refresh(eye, inputs.clone(), |_| true, |_, _| Some(0.));
            cached += start.elapsed();
            assert_eq!(cache.plan, expected);
        }
        eprintln!(
            "{} draw instances, full {:?}, cached {:?} per frame",
            cache.plan.instance_count,
            full / 60,
            cached / 60
        );
    }
}
