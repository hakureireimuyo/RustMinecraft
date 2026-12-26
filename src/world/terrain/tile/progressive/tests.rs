use super::*;
use crate::world::terrain::{Terrain, TerrainConfig};
use std::cell::{Cell as Counter, RefCell};

#[derive(Default)]
struct World {
    columns: HashMap<Point, Vec<BlockId>>,
    versions: HashMap<Cell, u64>,
    clock: u64,
    reads: Counter<usize>,
    samples: RefCell<Vec<(Point, i32)>>,
    terrain: Option<Terrain>,
}

impl World {
    fn set(&mut self, p: Point, blocks: Vec<BlockId>) {
        self.clock += 1;
        self.columns.insert(p, blocks);
        for level in 1..=16 {
            self.versions.insert(Cell::containing(p, level), self.clock);
        }
    }
}

impl Source for World {
    type Error = Point;
    fn revision(&self, cell: Cell) -> Result<Option<u64>, Point> {
        Ok(self.versions.get(&cell).copied())
    }
    fn column(&self, point: Point) -> Result<Bands, Point> {
        self.reads.set(self.reads.get() + 1);
        let blocks = self.columns.get(&point).ok_or(point)?;
        Ok(Bands::column((0u16..).zip(blocks.iter().copied())))
    }
    fn estimate(&self, point: Point, step: i32) -> Bands {
        assert!(!self.columns.contains_key(&point));
        self.samples.borrow_mut().push((point, step));
        if let Some(terrain) = &self.terrain {
            let mut spans = Vec::new();
            terrain.sample_far_column(point[0] as f32, point[1] as f32, step, &mut spans);
            return Bands::column(
                spans
                    .into_iter()
                    .flat_map(|s| (s.start..s.end).map(move |y| (y, s.material(y)))),
            );
        }
        Bands::column([(0, block::STONE)])
    }
}

#[test]
fn mixed_display_never_promotes_estimates_or_refills_air() {
    let mut world = World::default();
    let mut cache = Cache::default();
    let cell = Cell::containing([0, 0], 2);
    assert_eq!(
        cache.request(&world, cell).unwrap().at(0),
        &[(block::STONE, 4)]
    );
    world.set([0, 0], vec![block::STONE]);
    world.set([1, 0], vec![block::AIR]);
    let display = cache.request(&world, cell).unwrap();
    assert_eq!(display.at(0), &[(block::STONE, 3)]);
    assert!(Arc::ptr_eq(&display, &cache.request(&world, cell).unwrap()));
    let parent = Cell::containing([0, 0], 3);
    assert_eq!(
        cache.request(&world, parent).unwrap().at(0),
        &[(block::STONE, 15)]
    );
    let known = &cache.0[&parent].known;
    assert_eq!(known.area, 2);
    assert_eq!(known.bands.at(0), &[(block::STONE, 1)]);
    assert_eq!(world.reads.get(), 2);
    assert_eq!(
        *world.samples.borrow(),
        [([0, 0], 2), ([0, 1], 2), ([0, 1], 4)]
    );
}

#[test]
fn only_requested_levels_and_stale_branches_rebuild() {
    let mut world = World::default();
    let mut cache = Cache::default();
    for x in 0..16 {
        for z in 0..16 {
            world.set([x, z], vec![block::STONE]);
        }
    }
    let cell = |level| Cell::containing([1, 1], level);
    cache.request(&world, cell(5)).unwrap();
    assert_eq!(cache.0.len(), 64 + 16 + 4 + 1);
    for id in [block::DIRT, block::AIR, block::GLASS] {
        world.set([1, 1], vec![id]);
    }
    assert_eq!(world.reads.replace(0), 256);
    for (level, rebuilt) in [(2, 1), (2, 0), (3, 1), (4, 1), (5, 1), (5, 0)] {
        let old: Vec<_> = cache.0.iter().map(|(&k, e)| (k, e.known.clone())).collect();
        let display = cache.request(&world, cell(level)).unwrap();
        assert_eq!(
            display.at(0),
            &[
                (block::STONE, 4u32.pow(level as u32 - 1) - 1),
                (block::GLASS, 1)
            ]
        );
        assert_eq!(
            old.iter()
                .filter(|(k, v)| !Arc::ptr_eq(&cache.0[k].known, v))
                .count(),
            rebuilt
        );
    }
    assert_eq!(world.reads.replace(0), 4);
    let old: Vec<_> = cache.0.iter().map(|(&k, e)| (k, e.known.clone())).collect();
    world.set([1, 1], vec![]);
    assert_eq!(
        cache.request(&world, cell(5)).unwrap().at(0),
        &[(block::STONE, 255)]
    );
    for (key, previous) in old {
        assert_eq!(
            !Arc::ptr_eq(&previous, &cache.0[&key].known),
            key == cell(key.level)
        );
    }
    assert_eq!(world.reads.get(), 4);
    assert!(world.samples.borrow().is_empty());
}

#[test]
fn seven_layers_and_materials_match_direct_voxel_counts() {
    let mut world = World::default();
    let palette = [block::STONE, block::WATER, block::GLASS, block::AIR];
    for x in -8..0 {
        for z in -8..0 {
            let mut blocks = vec![block::AIR; 20];
            for y in (0..20).step_by(3) {
                blocks[y] = palette[((-x * 5 - z + y as i32) % 4) as usize];
            }
            world.set([x, z], blocks);
        }
    }
    world.set([0, 0], vec![block::DIRT; 20]);
    let mut cache = Cache::default();
    let display = cache
        .request(&world, Cell::containing([-1, -1], 4))
        .unwrap();
    for y in 0..20 {
        let mut counts = std::collections::BTreeMap::new();
        for (&[x, _], col) in &world.columns {
            if x < 0 && col[y] != block::AIR {
                *counts.entry(col[y]).or_insert(0) += 1;
            }
        }
        assert_eq!(display.at(y as u16), counts.into_iter().collect::<Vec<_>>());
    }
    assert_eq!(world.reads.get(), 64);
}

#[test]
fn unexplored_terrain_samples_once_and_read_failure_stays_visible() {
    let mut world = World {
        terrain: Some(Terrain::new(TerrainConfig::from_seed(42))),
        ..World::default()
    };
    let mut cache = Cache::default();
    let cell = Cell::containing([0, 0], 8);
    let display = cache.request(&world, cell).unwrap();
    assert_eq!(display.at(0).iter().map(|(_, n)| n).sum::<u32>(), 128 * 128);
    assert_eq!(cache.0.len(), 1);
    world.set([0, 0], vec![]);
    world.columns.remove(&[0, 0]);
    assert_eq!(cache.request(&world, cell).unwrap_err(), [0, 0]);
    assert_eq!(*world.samples.borrow(), [([0, 0], 128)]);
}

#[test]
fn bridge_supports_do_not_fill_the_opening() {
    let mut world = World::default();
    for x in 0..4 {
        for z in 0..4 {
            let mut column = vec![block::AIR; 12];
            column[..3].fill(block::WATER);
            if z == 1 || z == 2 {
                column[9..].fill(block::STONE);
                if x == 0 || x == 3 {
                    column[..9].fill(block::STONE);
                }
            }
            world.set([x, z], column);
        }
    }
    let mut cache = Cache::default();
    let display = cache.request(&world, Cell::containing([0, 0], 3)).unwrap();
    assert_eq!(display.at(2), &[(block::STONE, 4), (block::WATER, 12)]);
    for y in 3..9 {
        assert_eq!(display.at(y), &[(block::STONE, 4)]);
    }
    assert_eq!(display.at(9), &[(block::STONE, 8)]);
    assert!(display.at(12).is_empty());
}
