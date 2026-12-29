mod gameplay;
mod generated;
mod patches;
#[cfg(test)]
mod scale;
use super::{Changes, Definition, Result, Session, Voxels, WorldState, surfaces};
use crate::world::{
    Chunk, ChunkPos, ChunkSlot, GenerationTarget, MapKind, SurfaceChunk, TerrainConfig, World,
    block, terrain::tile::TileKey,
};
pub(in crate::world) use patches::{Patch, TileBuild, TileInput};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, Weak},
};

// Hold the gate only for database access, never during terrain or mesh generation.
type ReaderGate = Arc<Mutex<Weak<Mutex<Storage>>>>;

pub(in crate::world) struct Runtime {
    storage: Arc<Mutex<Storage>>,
    timers: Arc<Mutex<Changes>>,
    readers: ReaderGate,
    region: Arc<Mutex<Region>>,
    leaf_locks: Arc<[Mutex<()>; 32]>,
    #[cfg(test)]
    metrics: Arc<scale::Metrics>,
    pub(in crate::world) baked: Option<Arc<crate::world::ChunkStore>>,
}
#[derive(Clone)]
pub(in crate::world) struct ReaderHandle {
    readers: ReaderGate,
    region: Arc<Mutex<Region>>,
    leaf_locks: Arc<[Mutex<()>; 32]>,
    #[cfg(test)]
    metrics: Arc<scale::Metrics>,
}

pub(in crate::world) struct CommitHandle(Arc<Mutex<Storage>>);

pub(super) struct Storage {
    pub(super) session: Session,
    pub(super) cache: Option<rusqlite::Connection>,
    timers: Arc<Mutex<Changes>>,
}

// The scheduler must not wait for a database transaction to move the activity window.
#[derive(Default)]
struct Region {
    active: HashSet<ChunkPos>,
    live: HashMap<ChunkPos, Weak<SurfaceChunk>>,
    changed: HashSet<ChunkPos>,
    view: Option<(ChunkPos, i32, i32, bool)>,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Wait for the current read and prevent queued jobs from extending the world lock.
        *self.readers.lock().unwrap_or_else(|e| e.into_inner()) = Weak::new();
    }
}

impl Runtime {
    pub(in crate::world) fn with_active<T>(
        &self,
        f: impl FnOnce(&HashSet<ChunkPos>) -> T,
    ) -> Result<T> {
        let region = self.region.lock().map_err(|_| "活动区锁损坏")?;
        Ok(f(&region.active))
    }

    pub(in crate::world) fn reader(&self) -> ReaderHandle {
        ReaderHandle {
            readers: self.readers.clone(),
            region: self.region.clone(),
            leaf_locks: self.leaf_locks.clone(),
            #[cfg(test)]
            metrics: self.metrics.clone(),
        }
    }

    pub(in crate::world) fn writer(&self) -> CommitHandle {
        CommitHandle(self.storage.clone())
    }

    pub(in crate::world) fn mark_changed(&self, pos: ChunkPos) {
        self.region
            .lock()
            .expect("活动区锁损坏")
            .changed
            .insert(pos);
    }

    pub(in crate::world) fn share(&self, p: ChunkPos, chunk: &Chunk) {
        self.region
            .lock()
            .expect("活动区锁损坏")
            .live
            .insert(p, chunk.weak_surface());
    }

    pub(in crate::world) fn update_active(
        &self,
        active: HashSet<ChunkPos>,
        view: (ChunkPos, i32, i32, bool),
    ) -> (Vec<(ChunkPos, bool)>, Vec<ChunkPos>) {
        let mut region = self.region.lock().expect("活动区锁损坏");
        let old = std::mem::replace(&mut region.active, active);
        let arrived = region.active.difference(&old).copied().collect();
        region.view = Some(view);
        // A retiring full slot can feed the leaf builder until the slot is replaced.
        region.live.retain(|_, surface| surface.strong_count() > 0);
        let mut departed = Vec::new();
        for p in old {
            if !region.active.contains(&p) {
                departed.push((p, region.changed.remove(&p)));
            }
        }
        (departed, arrived)
    }
}

impl CommitHandle {
    pub(in crate::world) fn save_progress(&self, state: WorldState) -> Result<()> {
        let _timer = crate::runtime_log::SAVE.start();
        let mut db = self.0.lock().map_err(|_| "世界会话锁损坏")?;
        let bag = db.session.header.bag;
        db.checkpoint(state, &mut [], bag, &Changes::new())
    }

    pub(in crate::world) fn publish(&self, batch: &[(ChunkPos, &Chunk)]) -> Result<()> {
        let wait = crate::runtime_log::WRITE_WAIT.start();
        let mut storage = self.0.lock().map_err(|_| "世界会话锁损坏")?;
        drop(wait);
        let _timer = crate::runtime_log::COMMIT.start();
        let session = &mut storage.session;
        let mut chunks = batch
            .iter()
            .map(|&(p, c)| Voxels::generated(&session.header, p, c))
            .collect::<Result<Vec<_>>>()?;
        session.save_chunks(session.header.progress, &mut chunks)?;
        Ok(())
    }
}

impl ReaderHandle {
    fn access<T>(&self, f: impl FnOnce(&Storage) -> Result<T>) -> Result<T> {
        let wait = crate::runtime_log::DB_WAIT.start();
        let gate = self.readers.lock().map_err(|_| "世界读取锁损坏")?;
        let owner = gate.upgrade().ok_or("世界会话已关闭")?;
        let db = owner.lock().map_err(|_| "世界会话锁损坏")?;
        drop(wait);
        let _timer = crate::runtime_log::DB_ACCESS.start();
        f(&db)
    }

    pub(in crate::world) fn load(
        &self,
        p: ChunkPos,
        target: GenerationTarget,
    ) -> Result<Option<ChunkSlot>> {
        match target {
            GenerationTarget::Full => {
                let data = self.access(|db| db.load_live(p))?;
                data.map(|v| Ok(ChunkSlot::Full(Box::new(v.into_chunk(None)?))))
                    .transpose()
            }
            GenerationTarget::Surface(step) => Ok(self
                .sample_leaf(p, step)?
                .map(|s| ChunkSlot::Surface(Box::new(s)))),
        }
    }
}

impl World {
    pub(crate) fn open_saved(
        dir: &Path,
        config: TerrainConfig,
        kind: MapKind,
    ) -> Result<(Self, f32)> {
        Self::open_play(Some(dir), config, kind)
    }

    pub(crate) fn open_temporary(config: TerrainConfig, kind: MapKind) -> Result<Self> {
        Self::open_play(None, config, kind).map(|(world, _)| world)
    }

    fn open_play(dir: Option<&Path>, config: TerrainConfig, kind: MapKind) -> Result<(Self, f32)> {
        let height = config.height.try_into()?;
        let definition = match kind.algorithm() {
            Some(algorithm) => Definition::Terrain {
                seed: config.seed,
                algorithm,
                height,
                biome: config.biome,
                persistence: config.persistence,
                wobble: config.wobble,
            },
            None => Definition::scene(kind.name(), height)?,
        };
        let session = if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            let path = dir.join("world.sqlite");
            Session::open(&path, (!path.try_exists()?).then(|| definition.clone()))?
        } else {
            Session::temporary(&definition)?
        };
        if session.header.definition != definition {
            return Err("世界生成参数与数据库不一致，请恢复原参数或另建世界".into());
        }
        let elapsed = session.header.progress.elapsed_seconds;
        log::info!(target: "runtime", "database opened elapsed_s={elapsed:.2}");
        let cache = surfaces::open(&dir.map(|d| d.join("cache.sqlite")).unwrap_or_default())
            .map_err(|e| log::warn!("远景缓存不可用: {e}"))
            .ok();
        log::info!(target: "runtime", "database cache_available={}", cache.is_some());
        let baked = dir
            .zip(kind.algorithm())
            .and_then(|(dir, algorithm)| {
                crate::world::ChunkStore::baked(
                    dir,
                    crate::world::CacheKey::from_terrain(&config, algorithm),
                )
            })
            .map(Arc::new);
        let bag = session.header.bag;
        let timers = Arc::default();
        let storage = Arc::new(Mutex::new(Storage {
            session,
            cache,
            timers: Arc::clone(&timers),
        }));
        let runtime = Runtime {
            timers,
            readers: Arc::new(Mutex::new(Arc::downgrade(&storage))),
            storage,
            region: Default::default(),
            leaf_locks: Default::default(),
            #[cfg(test)]
            metrics: Default::default(),
            baked,
        };
        let mut world = Self::with_map(config, kind);
        world.simulation.bag = bag;
        world.stream.start_writer(runtime.writer())?;
        world.tiles.database = Some(runtime.reader());
        world.database = Some(runtime);
        Ok((world, elapsed))
    }

    pub(in crate::world) fn commit_changes(
        &mut self,
        changes: &[mc_simulation::Change],
    ) -> Result<()> {
        let db = self.database.as_ref().ok_or("TEMPORARY WORLD")?;
        let mut edits = std::collections::BTreeMap::new();
        for change in changes {
            let [x, _, z] = change.cell;
            let pos = ChunkPos::from_block(x, z);
            edits
                .entry((pos.x, pos.z))
                .or_insert_with(Vec::new)
                .push(change);
        }
        let mut storage = db.storage.lock().map_err(|_| "世界会话锁损坏")?;
        let mut bag = self.simulation.bag;
        let mut entities = Changes::new();
        let mut batch = Vec::with_capacity(edits.len());
        let mut ready = Vec::with_capacity(edits.len());
        for ((x, z), changes) in edits {
            let pos = ChunkPos::new(x, z);
            let old = self.chunk(pos).ok_or("CHUNK NOT ACTIVE")?;
            let mut data = storage.load_live(pos)?.ok_or("活动区块缺失")?;
            if old.entities != data.entities {
                return Err("方块实体与存档不一致，取消本次操作".into());
            }
            let mut columns = std::collections::BTreeSet::new();
            for change in changes {
                let [x, _, z] = change.cell;
                if data.state(change.cell)? != change.before {
                    return Err(
                        format!("体素状态与存档不一致，取消本次操作 {:?}", change.cell).into(),
                    );
                }
                if change.before.definition().entity != change.after.definition().entity
                    && let Some(entity) = data.entities.remove(&change.cell)
                {
                    bag = entity.recover(bag)?;
                    entities.insert(change.cell, (entity, Default::default()));
                }
                data.set_state(change.cell, change.after)?;
                columns.insert((ChunkPos::local_x(x), ChunkPos::local_z(z)));
            }
            ready.push((pos, data.clone().into_chunk(Some((old, &columns)))?));
            batch.push(data);
        }
        let progress = storage.session.header.progress;
        storage.checkpoint(progress, &mut batch, bag, &entities)?;
        drop(storage);
        self.simulation.bag = bag;
        for (pos, _) in &ready {
            db.mark_changed(*pos);
        }
        for (pos, chunk) in ready {
            self.install_slot(pos, ChunkSlot::Full(Box::new(chunk)));
            self.edited.push(pos);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::database::tests::Temp;
    use std::time::{Duration, Instant};
    mod gameplay;
    mod multi_cell;

    fn open(dir: &Path) -> Result<(World, f32)> {
        World::open_saved(
            dir,
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::Natural,
        )
    }
    fn advance(world: &mut World, center: ChunkPos) -> Vec<ChunkPos> {
        let result = world.stream(
            center,
            0,
            0,
            16,
            16,
            Instant::now() + Duration::from_secs(10),
        );
        assert_eq!(world.storage_error, None);
        assert_eq!(world.pending_count(), 0);
        result
    }
    fn count(world: &World, cache: bool) -> i64 {
        let db = world.database.as_ref().unwrap().storage.lock().unwrap();
        if cache {
            db.cache
                .as_ref()
                .unwrap()
                .query_row("SELECT count(*) FROM lod_patches", [], |r| r.get(0))
                .unwrap()
        } else {
            db.session
                .db
                .query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))
                .unwrap()
        }
    }
    #[test]
    fn superflat_uses_identical_layers_and_keeps_edits_across_reopen() -> Result<()> {
        use crate::world::{ColumnStep, FLAT_FLOOR};
        let dir = Temp::new();
        let flat = || {
            World::open_saved(
                &dir.0,
                TerrainConfig::from_seed(42).with_height(512),
                MapKind::Superflat,
            )
        };
        let (mut world, _) = flat()?;
        let pos = ChunkPos::new(0, 0);
        for step in [
            ColumnStep::Exact,
            ColumnStep::Two,
            ColumnStep::Four,
            ColumnStep::Eight,
        ] {
            let surface = world.terrain.surface_page(ChunkPos::new(-150, 302), step);
            let layers = [
                block::STONE,
                block::DIRT,
                block::DIRT,
                block::DIRT,
                block::DIRT,
                block::GRASS,
                block::AIR,
            ];
            for (y, id) in layers.into_iter().enumerate() {
                assert_eq!(surface.get(15, y, 15), id);
            }
        }
        let key = TileKey::new(0, 0, 0);
        assert!(
            world
                .tile_summary(key)?
                .height_grid
                .iter()
                .all(|&h| h == FLAT_FLOOR)
        );
        assert_eq!(count(&world, false), 0);
        advance(&mut world, pos);
        assert_eq!(world.chunk(pos).unwrap().surface().plants(), Some(&[][..]));
        assert_eq!(world.block_at(0, 5, 0), block::GRASS);
        world.set_block([0, 6, 0], block::GLASS)?;
        drop(world);
        let (mut world, _) = flat()?;
        let summary = world.tile_summary(key)?;
        assert_eq!(summary.height_grid[0], 7);
        assert_eq!(summary.height_grid.last(), Some(&FLAT_FLOOR));
        advance(&mut world, pos);
        assert_eq!(world.block_at(0, 6, 0), block::GLASS);
        Ok(())
    }

    #[test]
    fn generated_tile_reopens_repairs_and_yields_to_saved_edges() -> Result<()> {
        let dir = Temp::new();
        let key = TileKey::new(0, -1, -1);
        let (world, _) = open(&dir.0)?;
        let first = world.tile_summary(key)?;
        assert_eq!(count(&world, false), 0);
        drop(world);
        let (mut world, _) = open(&dir.0)?;
        let reader = world.database.as_ref().unwrap().reader();
        assert_eq!(reader.generated_tile(key, 512), Some(first.clone()));
        reader.access(|db| {
            db.cache
                .as_ref()
                .unwrap()
                .execute("UPDATE generated_tiles SET checksum=-1", [])?;
            Ok(())
        })?;
        assert!(reader.generated_tile(key, 512).is_none());
        assert_eq!(world.tile_summary(key)?, first);
        assert!(reader.generated_tile(key, 512).is_some());
        world.set_active_chunks([ChunkPos::new(0, 0)]);
        advance(&mut world, ChunkPos::new(40, 40));
        assert!(world.set_block([0, 511, 0], block::GLOWSTONE)?);
        assert_eq!(world.tile_summary(key)?.height_grid.last(), Some(&512));
        assert_eq!(reader.generated_tile(key, 512), Some(first));
        Ok(())
    }

    #[test]
    fn removed_natural_plant_stays_removed_after_reopen() -> Result<()> {
        use crate::world::terrain::Biome;
        let dir = Temp::new();
        let config = TerrainConfig::from_seed(42)
            .with_height(1024)
            .with_biome(Some(Biome::Steppe));
        let open_world = || World::open_saved(&dir.0, config, MapKind::Natural);
        let (mut world, _) = open_world()?;
        let pos = ChunkPos::new(-1, 0);
        advance(&mut world, pos);
        let plant = world.chunk(pos).unwrap().surface().plants().unwrap()[0];
        let (ox, oz) = pos.origin();
        let [x, y, z] = [
            ox + i32::from(plant.x),
            i32::from(plant.y),
            oz + i32::from(plant.z),
        ];
        assert_eq!(world.block_at(x, y, z), plant.id);
        assert!(block::is_plant(plant.id));
        assert!(world.set_block([x, y, z], block::AIR)?);
        drop(world);
        let (mut world, _) = open_world()?;
        advance(&mut world, pos);
        assert_eq!(world.block_at(x, y, z), block::AIR);
        assert!(
            !world
                .chunk(pos)
                .unwrap()
                .surface()
                .plants()
                .unwrap()
                .contains(&plant)
        );
        assert!(world.set_block([x, y, z], block::LAVENDER)?);
        drop(world);
        let (mut world, _) = open_world()?;
        advance(&mut world, pos);
        assert_eq!(world.block_at(x, y, z), block::LAVENDER);
        Ok(())
    }

    #[test]
    fn stale_neighbor_cancels_the_whole_edit_before_publication() -> Result<()> {
        let dir = Temp::new();
        let center = ChunkPos::new(0, 0);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, center);
        let base = [-1, 495, 0];
        let neighbor = [0, 495, 0];
        let torch = block::StateId::from_key("torch[lit=true,mount=west]").unwrap();
        world.set_block(base, block::STONE)?;
        world.set_state(neighbor, torch)?;
        world.edited.clear();
        // Simulate a newer persisted neighbor while the host still sees the attached torch.
        {
            let mut storage = world.database.as_ref().unwrap().storage.lock().unwrap();
            let session = &mut storage.session;
            let mut data = session.load(center)?.unwrap();
            data.set(neighbor, block::GLASS)?;
            session.save_chunks(session.header.progress, &mut [data])?;
        }
        let error = world.set_block(base, block::AIR).unwrap_err();
        assert!(error.to_string().contains("体素状态与存档不一致"));
        assert!(world.edited.is_empty());
        assert_eq!(world.block_at(-1, 495, 0), block::STONE);
        assert_eq!(world.state_at(0, 495, 0), Some(torch));
        drop(world);
        let (mut reopened, _) = open(&dir.0)?;
        advance(&mut reopened, center);
        assert_eq!(reopened.block_at(-1, 495, 0), block::STONE);
        assert_eq!(reopened.block_at(0, 495, 0), block::GLASS);
        Ok(())
    }

    #[test]
    fn support_loss_commits_only_attached_neighbors_across_boundaries() -> Result<()> {
        let dir = Temp::new();
        let center = ChunkPos::new(0, 0);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, center);
        let base = [0, 495, 0];
        world.set_block(base, block::STONE)?;
        let attachments = [
            ([0, 496, 0], "floor"),
            ([-1, 495, 0], "east"),
            ([1, 495, 0], "west"),
            ([0, 495, -1], "south"),
            ([0, 495, 1], "north"),
        ];
        for (p, mount) in attachments {
            let lit = p[0] >= 0;
            world.set_state(
                p,
                block::StateId::from_key(&format!("torch[lit={lit},mount={mount}]")).unwrap(),
            )?;
        }
        world.set_block(base, block::GLASS)?;
        for ([x, y, z], _) in attachments {
            assert_eq!(world.block_at(x, y, z), block::TORCH);
        }
        world.set_block([2, 495, 0], block::STONE)?;
        let other = block::StateId::from_key("torch[lit=true,mount=east]").unwrap();
        world.set_state([1, 495, 0], other)?;
        world.edited.clear();
        let sql = |w: &World, query| -> Result<()> {
            w.database
                .as_ref()
                .unwrap()
                .storage
                .lock()
                .unwrap()
                .session
                .db
                .execute_batch(query)?;
            Ok(())
        };
        sql(&world, "PRAGMA query_only=ON;")?;
        assert!(world.set_block(base, block::STONE_SLAB).is_err());
        assert!(world.edited.is_empty());
        assert_eq!(world.block_at(0, 495, 0), block::GLASS);
        for ([x, y, z], _) in attachments {
            assert_eq!(world.block_at(x, y, z), block::TORCH);
        }
        sql(&world, "PRAGMA query_only=OFF;")?;
        world.set_block(base, block::STONE_SLAB)?;
        assert_eq!(world.edited.len(), 3);
        let check = |world: &World| {
            assert_eq!(world.block_at(0, 495, 0), block::STONE_SLAB);
            for ([x, y, z], _) in attachments {
                assert_eq!(
                    world.state_at(x, y, z),
                    Some(if x == 1 { other } else { block::StateId::AIR })
                );
            }
        };
        check(&world);
        drop(world);
        let (mut reopened, _) = open(&dir.0)?;
        advance(&mut reopened, center);
        check(&reopened);
        Ok(())
    }

    #[test]
    fn special_shapes_survive_reload_and_mesh_with_shared_uv_corners() -> Result<()> {
        use crate::world::mesher::{YRange, build_loaded_mesh_range};
        use glam::Vec3;
        let dir = Temp::new();
        let pos = ChunkPos::new(-1, 0);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, pos);
        let torch = block::StateId::from_key("torch[lit=true,mount=west]").unwrap();
        world.set_state([-2, 496, 2], torch)?;
        world.set_block([-3, 495, 2], block::STONE_SLAB)?;
        let upper = block::StateId::stone_slab(true);
        world.set_state([-3, 493, 2], upper)?;
        world.set_block([-4, 495, 2], block::STONE)?;
        drop(world);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, pos);
        assert_eq!(world.state_at(-2, 496, 2), Some(torch));
        let pick = |y| world.pick(Vec3::new(-1., y, 2.5), Vec3::NEG_X).map(|h| h.0);
        assert_eq!(world.state_at(-3, 493, 2), Some(upper));
        assert_eq!(pick(493.25), None);
        assert_eq!(pick(493.75), Some([-3, 493, 2]));
        let feet = Vec3::new(-2.5, 493., 2.5);
        assert!(!crate::player::occupied(&world, feet, 0.5));
        assert!(crate::player::occupied(&world, feet, 0.51));
        assert_eq!(pick(495.25), Some([-3, 495, 2]));
        assert_eq!(pick(495.75), Some([-4, 495, 2]));
        assert_eq!(pick(496.75), Some([-2, 496, 2]));
        // The wall torch has a sloping shaft, with no horizontal support mesh.
        assert_eq!(pick(496.1), Some([-2, 496, 2]));
        assert!(world.pick(Vec3::new(-1.68, 496.12, 1.), Vec3::Z).is_none());
        assert_eq!(world.pick(Vec3::new(-10.5, 495.25, 2.5), Vec3::X), None);
        assert_eq!(world.pick(Vec3::new(-1., 495.25, 2.5), Vec3::ZERO), None);
        assert!(crate::player::occupied(
            &world,
            Vec3::new(-2.5, 495.49, 2.5),
            1.8
        ));
        assert!(!crate::player::occupied(
            &world,
            Vec3::new(-2.5, 495.5, 2.5),
            1.8
        ));
        assert!(!crate::player::occupied(
            &world,
            Vec3::new(-1.5, 496., 2.5),
            1.8
        ));
        // Glide down onto the lower slab, then walk up the remaining half block.
        let mut camera = crate::camera::Camera::new(Vec3::new(-2.5, 496., 2.5), 0., 0.);
        let mut movement =
            crate::player::Movement::Glide(crate::player::Elytra::open(&camera, Vec3::NEG_Y * 8.));
        movement.advance(&mut camera, Vec3::ZERO, 8., false, 0.1, &world);
        assert!(matches!(movement, crate::player::Movement::Walk(_)));
        assert!((camera.position.y - (495.5 + 1.62)).abs() < 0.001);
        movement.advance(&mut camera, Vec3::NEG_X, 8., false, 0.2, &world);
        assert!((camera.position.y - (496. + 1.62)).abs() < 0.001);
        for greedy in [false, true] {
            let mesh = build_loaded_mesh_range(
                &world,
                pos,
                greedy,
                [-16, 0, 0],
                1,
                YRange::new(495, 497).unwrap(),
            )
            .unwrap();
            assert_eq!(mesh.holes, 0);
            assert_eq!(mesh.section_counts[31], 28 * 3);
            let special: Vec<_> = mesh
                .vertices
                .iter()
                .filter(|v| v.is_model_corner())
                .collect();
            assert_eq!(special.len(), (12 + 28) * 3);
            let mut wall = 0;
            for v in special {
                let slot = (v.packed >> 8) as u16 as usize;
                let index = ((v.packed >> 24) << 14 | u32::from(v.pos[3] & 0x3fff)) as usize;
                let tri = &block::mesh_library().triangles[index / 3];
                if slot == torch.slot() {
                    wall += 1;
                    assert_eq!(
                        block::mesh_library().materials[tri.material as usize].name,
                        "torch"
                    );
                } else {
                    assert_eq!(slot, block::StateId::stone_slab(false).slot());
                    assert!(tri.corners[index % 3][1] <= 0.5);
                }
            }
            assert_eq!(wall, 28 * 3);
        }
        Ok(())
    }

    #[test]
    fn furnace_direction_survives_a_real_save_and_reopen() -> Result<()> {
        use crate::creative::{Action, Inventory};
        use crate::player::Movement;
        use glam::Vec3;
        let dir = Temp::new();
        let center = ChunkPos::new(-1, 0);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, center);
        let mut inv = Inventory::default();
        let furnace = block::StateId::default_for(block::FURNACE).unwrap();
        assert_eq!(
            inv.catalog
                .iter()
                .filter(|s| s.block() == block::FURNACE)
                .count(),
            1
        );
        inv.slots[0] = furnace;
        for (i, facing) in block::Facing::ALL.into_iter().enumerate() {
            let p = [-12 + i as i32 * 3, 494, 5];
            world.set_block(p, block::STONE)?;
            let delta = [Vec3::NEG_Z, Vec3::X, Vec3::Z, Vec3::NEG_X][i];
            let eye = Vec3::new(p[0] as f32 + 0.5, 498., 5.5) + delta;
            assert!(inv.interact(
                &mut world,
                &Movement::Free,
                eye,
                -delta - Vec3::Y * 3.,
                Action::Place
            )?);
            assert_eq!(world.state_at(p[0], 495, 5), furnace.with_facing(facing));
        }
        drop(world);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, center);
        for (i, name) in ["north", "east", "south", "west"].into_iter().enumerate() {
            let state = world.state_at(-12 + i as i32 * 3, 495, 5).unwrap();
            assert_eq!(state.key(), format!("furnace[facing={name}]"));
            assert_eq!(
                state.resolve().model.geometry,
                furnace.resolve().model.geometry
            );
        }
        Ok(())
    }

    #[test]
    fn commanded_states_survive_reopen_without_changing_material() -> Result<()> {
        use crate::command::{Command, parse};
        let dir = Temp::new();
        let pos = ChunkPos::new(-1, 0);
        let (mut world, _) = open(&dir.0)?;
        assert_eq!(world.state_at(-1, 511, 0), None);
        advance(&mut world, pos);
        let Command::SetBlock(p, off) = parse("/setblock -1 511 0 GLOWSTONE[LIT=FALSE]")? else {
            panic!()
        };
        let on = block::StateId::from_command("glowstone").unwrap();
        assert_eq!(on.resolve().key, "glowstone[lit=true]");
        assert!(world.set_state(p, on)?);
        assert!(world.set_state(p, off)?);
        assert!(!world.set_state(p, off)?);
        assert!(world.set_state([-2, 511, 0], on)?);
        assert_eq!(world.state_at(-1, 511, 0), Some(off));
        drop(world);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, pos);
        assert_eq!(world.state_at(-1, 511, 0), Some(off));
        assert_eq!(world.state_at(-2, 511, 0), Some(on));
        assert_eq!(world.block_at(-1, 511, 0), block::GLOWSTONE);
        assert_eq!(world.state_at(-1, 512, 0), None);
        assert!(world.set_block(p, block::GLOWSTONE)?);
        assert_eq!(world.state_at(-1, 511, 0), Some(on));
        Ok(())
    }

    #[test]
    fn runtime_edit_depart_tile_reopen() -> Result<()> {
        let dir = Temp::new();
        let (mut world, time) = open(&dir.0)?;
        assert_eq!(time, 0.0);
        assert!(open(&dir.0).is_err());
        let pos = ChunkPos::new(0, 0);
        let far = ChunkPos::new(40, 40);
        let point = [0, 511, 0];
        let tile = TileKey::new(0, 0, 0);
        world.tile_summary(tile)?;
        assert_eq!(count(&world, false), 0);
        advance(&mut world, pos);
        let stats = world.stream_stats();
        assert_eq!((stats.cache_hits, stats.cache_misses), (0, 5));
        assert!(world.set_block(point, block::GLOWSTONE)?);
        assert!(!world.set_block(point, block::GLOWSTONE)?);
        assert_eq!(world.block_at(0, 511, 0), block::GLOWSTONE);
        assert!(advance(&mut world, pos).contains(&pos));
        assert_eq!(world.tile_summary(tile)?.height_grid[0], 512);
        world.tile_summary(TileKey::new(4, 0, 0))?;
        assert_eq!(count(&world, true), 0);
        world.set_active_chunks([pos, pos]);
        advance(&mut world, far);
        assert!(world.chunk(pos).is_some());
        world.set_active_chunks([]);
        advance(&mut world, far);
        assert!(world.chunk(pos).is_none());
        assert!(world.set_block(point, block::AIR).is_err());
        let records = count(&world, false);
        assert_eq!(world.tile_summary(tile)?.height_grid[0], 512);
        let fine = count(&world, true);
        assert!(fine > 0);
        assert_eq!(
            world.tile_summary(TileKey::new(3, 0, 0))?.height_grid[0],
            512
        );
        assert!(count(&world, true) > fine);
        assert_eq!(count(&world, false), records);
        world.save_progress(WorldState {
            elapsed_seconds: 123.0,
        })?;
        drop(world);
        let (mut world, time) = open(&dir.0)?;
        assert_eq!(time, 123.0);
        assert_eq!(world.tile_summary(tile)?.height_grid[0], 512);
        advance(&mut world, pos);
        let stats = world.stream_stats();
        assert_eq!((stats.cache_hits, stats.cache_misses), (5, 0));
        assert_eq!(world.block_at(0, 511, 0), block::GLOWSTONE);
        assert!(world.set_block(point, block::AIR)?);
        advance(&mut world, far);
        assert!(world.tile_summary(tile)?.height_grid[0] < 512);
        drop(world);
        std::fs::remove_file(dir.0.join("cache.sqlite"))?;
        let (world, _) = open(&dir.0)?;
        assert!(world.tile_summary(TileKey::new(3, 0, 0))?.height_grid[0] < 512);
        Ok(())
    }

    #[test]
    fn cancelled_generation_never_writes_and_failed_edit_never_publishes() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        world.use_manual_stream();
        world.advance_stream(p, 0, 0, 1, 0, Instant::now() + Duration::from_secs(1));
        let result = World::execute_manual_compute(world.take_manual_compute().unwrap());
        world.deliver_manual_compute(result);
        world.advance_stream(ChunkPos::new(20, 20), 0, 0, 0, 0, Instant::now());
        assert_eq!(count(&world, false), 0);
        drop(world);
        let (mut world, _) = open(&dir.0)?;
        advance(&mut world, p);
        world
            .database
            .as_ref()
            .unwrap()
            .storage
            .lock()
            .unwrap()
            .session
            .db
            .execute_batch("PRAGMA query_only=ON;")?;
        assert!(world.set_block([0, 511, 0], block::STONE).is_err());
        assert_eq!(world.block_at(0, 511, 0), block::AIR);
        assert!(world.edited.is_empty());
        Ok(())
    }

    #[test]
    fn demotion_and_tile_share_one_leaf_without_rereading_sections() -> Result<()> {
        use crate::world::ColumnStep;
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        advance(&mut world, p);
        world.set_block([0, 511, 0], block::GLOWSTONE)?;
        let runtime = world.database.as_ref().unwrap();
        let reader = runtime.reader();
        runtime.update_active(HashSet::new(), (ChunkPos::new(40, 40), 0, 0, true));
        {
            let db = runtime.storage.lock().unwrap();
            // Shadow only this temporary world's section table. Metadata remains readable.
            db.session
                .db
                .execute_batch("CREATE TEMP TABLE sections(unavailable INTEGER)")?;
            assert!(db.session.load(p).is_err());
            db.cache.as_ref().unwrap().execute_batch(
                "CREATE TEMP TABLE writes(cx INTEGER,cz INTEGER);
                 CREATE TEMP TRIGGER track AFTER INSERT ON lod_patches BEGIN
                 INSERT INTO writes VALUES(new.cx,new.cz); END;",
            )?;
        }
        let key = TileKey::new(0, 0, 0);
        std::thread::scope(|scope| {
            let near = scope.spawn(|| {
                reader
                    .load(p, GenerationTarget::Surface(ColumnStep::Four))
                    .unwrap()
                    .unwrap()
            });
            let far = scope.spawn(|| reader.tile(key).unwrap());
            let page = near.join().unwrap();
            assert_eq!(page.get(0, 511, 0), block::GLOWSTONE);
            let mut spans = Vec::new();
            assert!(far.join().unwrap().sample(0, 0, &mut spans));
            assert_eq!(spans.last().unwrap().end, 512);
        });
        world.remove_slot(p);
        assert!(reader.region.lock().unwrap().live[&p].upgrade().is_none());
        for step in [
            ColumnStep::Exact,
            ColumnStep::Two,
            ColumnStep::Four,
            ColumnStep::Eight,
        ] {
            let slot = reader.load(p, GenerationTarget::Surface(step))?.unwrap();
            assert_eq!(slot.surface().step(), step);
            assert_eq!(slot.get(0, 511, 0), block::GLOWSTONE);
        }
        let db = world.database.as_ref().unwrap().storage.lock().unwrap();
        let cache = db.cache.as_ref().unwrap();
        let writes: i64 =
            cache.query_row("SELECT count(*) FROM writes WHERE cx=0 AND cz=0", [], |r| {
                r.get(0)
            })?;
        assert_eq!(writes, 1);
        let old_pages: bool = cache.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='surface_pages')",
            [],
            |r| r.get(0),
        )?;
        assert!(!old_pages);
        Ok(())
    }

    #[test]
    fn walking_demotes_real_blocks_and_never_promotes_unknown_surfaces() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        advance(&mut world, p);
        world.set_block([0, 511, 0], block::STONE)?;
        for x in [4, 5] {
            world.stream(
                ChunkPos::new(x, 0),
                0,
                80,
                128,
                128,
                Instant::now() + Duration::from_secs(10),
            );
            assert_eq!(world.storage_error, None);
            assert_eq!(world.pending_count(), 0);
            assert_eq!(world.chunk(p).is_some(), x == 4);
            assert_eq!(world.block_at(0, 511, 0), block::STONE);
        }
        let remote = ChunkPos::new(11, 0);
        assert!(matches!(world.slot(remote), Some(ChunkSlot::Surface(_))));
        let storage = world.database.as_ref().unwrap().storage.lock().unwrap();
        assert!(storage.session.load(remote)?.is_none());
        assert!(storage.session.load(p)?.is_some());
        Ok(())
    }

    #[test]
    fn known_empty_beats_generation_and_corrupt_cache_is_disposable() -> Result<()> {
        let dir = Temp::new();
        let (world, _) = open(&dir.0)?;
        let pos = ChunkPos::new(-2, -2);
        let tile = TileKey::new(0, -1, -1);
        let original = world.tile_summary(tile)?;
        assert!(original.height_grid[0] > 0);
        let runtime = world.database.as_ref().unwrap();
        {
            let mut storage = runtime.storage.lock().unwrap();
            let empty = Voxels::empty(&storage.session.header, pos)?;
            storage
                .session
                .save_chunks(WorldState::default(), &mut [empty])?;
        }
        let actual = world.tile_summary(tile)?;
        assert_eq!(actual.height_grid[0], 0);
        assert_eq!(actual.height_grid[16], original.height_grid[16]);
        runtime
            .storage
            .lock()
            .unwrap()
            .cache
            .as_ref()
            .unwrap()
            .execute("UPDATE lod_patches SET payload=x'00'", [])?;
        assert_eq!(world.tile_summary(tile)?, actual);
        assert_eq!(count(&world, false), 1);
        Ok(())
    }

    #[test]
    fn frozen_patches_merge_across_chunks_and_rebuild_only_the_requested_branch() -> Result<()> {
        use crate::world::terrain::tile::mesh::{
            NearMask, build_tile_mesh, build_visible_tile_mesh,
        };
        let dir = Temp::new();
        let (world, _) = open(&dir.0)?;
        let runtime = world.database.as_ref().unwrap();
        let key = TileKey::new(2, -1, -1);
        let first = ChunkPos::new(-8, -8);
        {
            let mut db = runtime.storage.lock().unwrap();
            let mut batch = vec![];
            for cz in -8..-6 {
                for cx in -8..-6 {
                    let mut v = Voxels::empty(&db.session.header, ChunkPos::new(cx, cz))?;
                    for z in cz * 16..cz * 16 + 16 {
                        for x in cx * 16..cx * 16 + 16 {
                            v.set([x, 490, z], block::STONE)?;
                            v.set([x, 491, z], block::GLOWSTONE)?;
                        }
                    }
                    batch.push(v);
                }
            }
            db.session.save_chunks(WorldState::default(), &mut batch)?;
        }
        let summary = world.tile_summary(key)?;
        assert_eq!(count(&world, true), 5);
        let mesh = build_tile_mesh(&summary);
        let faces = |mesh: &crate::world::terrain::tile::mesh::TileMesh| {
            mesh.vertices
                .chunks_exact(4)
                .filter(|q| {
                    matches!(q[0].packed & 7, 2 | 3)
                        && q[0].pos[0] < 32
                        && q[0].pos[2] <= 32
                        && q[0].pos[1] >= 490
                })
                .map(|q| {
                    (
                        q[0].packed & 7,
                        (q[0].packed >> 8) as u16,
                        q[2].pos[0],
                        q[0].pos[2].abs_diff(q[2].pos[2]),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            faces(&mesh),
            vec![(2, block::GLOWSTONE, 32, 32), (3, block::STONE, 32, 32)]
        );
        let mask = NearMask::new(key, &HashSet::from([(-2, -2)]));
        assert!(faces(&build_visible_tile_mesh(&summary, &mask)).is_empty());
        {
            let db = runtime.storage.lock().unwrap();
            db.cache.as_ref().unwrap().execute_batch("DELETE FROM lod_patches WHERE depth=0;
                CREATE TEMP TABLE writes(depth INTEGER);
                CREATE TEMP TRIGGER track AFTER INSERT ON lod_patches BEGIN INSERT INTO writes VALUES(new.depth); END;")?;
        }
        assert_eq!(world.tile_summary(key)?, summary);
        assert_eq!(count(&world, true), 1);
        // A coarser request uses the surviving parent without reloading the missing leaves.
        let coarse = TileKey::new(3, -1, -1);
        world.tile_summary(coarse)?;
        assert_eq!(count(&world, true), 2);
        let fine = TileKey::new(0, -4, -4);
        world.tile_summary(fine)?;
        assert_eq!(count(&world, true), 6);
        {
            let mut db = runtime.storage.lock().unwrap();
            let mut v = db.session.load(first)?.unwrap();
            v.set([-128, 492, -128], block::STONE)?;
            db.session.save_chunks(WorldState::default(), &mut [v])?;
            db.cache
                .as_ref()
                .unwrap()
                .execute_batch("DELETE FROM writes")?;
        }
        assert_eq!(world.tile_summary(fine)?.height_grid[0], 493);
        let writes = || -> Result<Vec<u32>> {
            let db = runtime.storage.lock().unwrap();
            let mut stmt = db
                .cache
                .as_ref()
                .unwrap()
                .prepare("SELECT depth FROM writes ORDER BY rowid")?;
            Ok(stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        };
        assert_eq!(writes()?, [0]);
        assert_eq!(world.tile_summary(key)?.height_grid[0], 493);
        assert_eq!(writes()?, [0, 1]);
        world.tile_summary(coarse)?;
        world.tile_summary(coarse)?;
        assert_eq!(writes()?, [0, 1, 2]);
        Ok(())
    }

    #[test]
    fn sliced_tile_retains_budget_cancels_and_resumes_without_partial_publication() -> Result<()> {
        use crate::world::terrain::tile::{TileSelectionConfig, scheduler::TileLimits};
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let key = TileKey::new(3, 0, 0);
        {
            let runtime = world.database.as_ref().unwrap();
            let mut db = runtime.storage.lock().unwrap();
            let mut batch = vec![];
            for z in 0..8 {
                for x in 0..8 {
                    let mut v = Voxels::empty(&db.session.header, ChunkPos::new(x, z))?;
                    v.set([x * 16, 490, z * 16], block::GLOWSTONE)?;
                    batch.push(v);
                }
            }
            db.session.save_chunks(WorldState::default(), &mut batch)?;
        }
        let view = TileSelectionConfig {
            camera: [128., 20., 128.],
            viewport_height_px: 1080.,
            vertical_fov_rad: 1.,
            view_radius_blocks: 1025.,
            near_clusters: Default::default(),
            world_height: 512,
            max_tiles: 128,
            near_plane_blocks: 0.5,
        };
        let deadline = || Instant::now() + Duration::from_secs(5);
        world.tiles.use_manual();
        world.tiles.set_limits(TileLimits {
            max_in_flight: 1,
            max_tasks_per_frame: 1,
            ..Default::default()
        });
        world.tiles.advance_view(view.clone(), deadline());
        let reserved = world.tiles.reserved_bytes();
        assert!(reserved > 0);
        assert_eq!(world.tiles.run_manual_slice(), key);
        assert!(world.tiles.published(key).is_none());
        assert_eq!(world.tiles.reserved_bytes(), reserved);
        assert_eq!(world.tiles.active_count(), 1);
        assert!(count(&world, true) <= 32);
        // An edit cancels a parked traversal immediately, without waiting for a worker.
        world.tiles.invalidate_chunk(ChunkPos::new(1, 1));
        assert_eq!(world.tiles.reserved_bytes(), 0);
        assert_eq!(world.tiles.active_count(), 0);
        world.tiles.advance(deadline());
        let before = count(&world, true);
        world.tiles.invalidate_chunk(ChunkPos::new(1, 1));
        assert_eq!(world.tiles.reserved_bytes(), reserved);
        assert_eq!(world.tiles.run_manual_slice(), key);
        assert_eq!(count(&world, true), before);
        assert_eq!(world.tiles.reserved_bytes(), 0);
        assert_eq!(world.tiles.dropped_stale(), 1);
        world.tiles.set_limits(TileLimits {
            max_reserved_bytes: reserved,
            ..world.tiles.limits()
        });
        let mut slices = 0;
        while world.tiles.published(key).is_none() {
            world.tiles.advance(deadline());
            assert_eq!(world.tiles.reserved_bytes(), reserved);
            assert_eq!(world.tiles.run_manual_slice(), key);
            slices += 1;
            assert!(slices < 128);
            assert_eq!(world.tiles.storage_error, None);
        }
        assert!(slices > 1);
        assert_eq!(world.tiles.reserved_bytes(), 0);
        assert_eq!(world.tiles.published_count(), 1);
        assert_eq!(count(&world, true), 84);
        let expected = world.tile_summary(key)?;
        assert_eq!(world.tiles.published(key), Some(&expected));

        // Repeat the cold build through the real Rayon queue, including a world reopen.
        drop(world);
        std::fs::remove_file(dir.0.join("cache.sqlite"))?;
        let (mut world, _) = open(&dir.0)?;
        world.tiles.set_limits(TileLimits {
            max_in_flight: 1,
            ..Default::default()
        });
        world.tiles.set_view(view);
        let end = deadline();
        while world.tiles.published(key).is_none() {
            world.tiles.advance(end);
            assert_eq!(world.tiles.storage_error, None);
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        assert_eq!(world.tiles.published(key), Some(&expected));
        Ok(())
    }

    fn prepare_batch(world: &mut World, p: ChunkPos) {
        world.use_manual_stream();
        world.advance_stream(p, 0, 0, 5, 0, Instant::now() + Duration::from_secs(2));
        for _ in 0..5 {
            let result = World::execute_manual_compute(world.take_manual_compute().unwrap());
            world.deliver_manual_compute(result);
        }
    }

    #[test]
    fn blocked_writer_does_not_block_movement_or_publish_stale_chunks() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        prepare_batch(&mut world, p);
        let db = world.database.as_ref().unwrap().storage.clone();
        let guard = db.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let runner = std::thread::spawn(move || {
            world.advance_stream(p, 0, 0, 0, 0, Instant::now());
            world
                .autosave_progress(WorldState {
                    elapsed_seconds: 41.0,
                })
                .unwrap();
            world.advance_stream(ChunkPos::new(20, 20), 0, 0, 0, 0, Instant::now());
            world.advance_stream(p, 0, 0, 5, 0, Instant::now() + Duration::from_secs(1));
            tx.send(world).ok();
        });
        let outcome = rx.recv_timeout(Duration::from_secs(3));
        drop(guard);
        runner.join().unwrap();
        let mut world = outcome.expect("移动或自动保存阻塞在世界库上");
        assert_eq!(world.stream_stats().io_in_flight, 5);
        assert!(world.stream_stats().reserved_bytes > 0);
        assert_eq!(world.manual_compute_job_count(), 0);
        assert_eq!(world.loaded_count(), 0);
        world.save_progress(WorldState {
            elapsed_seconds: 42.0,
        })?;
        world.advance_stream(p, 0, 0, 0, 0, Instant::now());
        assert_eq!(world.stream_stats().reserved_bytes, 0);
        assert_eq!(world.stream_stats().io_in_flight, 0);
        assert_eq!(world.loaded_count(), 0);
        assert_eq!(count(&world, false), 5);
        assert_eq!(
            db.lock().unwrap().session.header.progress.elapsed_seconds,
            42.0
        );
        world.advance_stream(p, 0, 0, 5, 0, Instant::now() + Duration::from_secs(1));
        assert_eq!(world.manual_compute_job_count(), 5);
        Ok(())
    }

    #[test]
    fn closing_world_releases_lock_even_with_an_active_reader() -> Result<()> {
        let dir = Temp::new();
        let (world, _) = open(&dir.0)?;
        let reader = world.database.as_ref().unwrap().reader();
        let pending = reader.clone();
        let (started, ready) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let task = std::thread::spawn(move || {
            pending
                .access(|_| {
                    started.send(()).unwrap();
                    let _ = wait.recv_timeout(Duration::from_millis(200));
                    Ok(())
                })
                .unwrap();
        });
        ready.recv().unwrap();
        drop(world);
        let reopened = open(&dir.0);
        let _ = release.send(());
        task.join().unwrap();
        let (_world, _) = reopened?;
        assert!(reader.access(|_| Ok(())).is_err());
        Ok(())
    }

    #[test]
    fn shutdown_drains_accepted_chunks_and_progress_without_polling() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        prepare_batch(&mut world, p);
        world.advance_stream(p, 0, 0, 0, 0, Instant::now());
        assert_eq!(world.loaded_count(), 0);
        world.autosave_progress(WorldState {
            elapsed_seconds: 123.0,
        })?;
        drop(world);
        let (world, time) = open(&dir.0)?;
        assert_eq!(time, 123.0);
        assert_eq!(count(&world, false), 5);
        Ok(())
    }

    #[test]
    fn failed_world_batch_releases_reservations_without_publication() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        let p = ChunkPos::new(0, 0);
        prepare_batch(&mut world, p);
        world
            .database
            .as_ref()
            .unwrap()
            .storage
            .lock()
            .unwrap()
            .session
            .db
            .execute_batch("PRAGMA query_only=ON")?;
        world.advance_stream(p, 0, 0, 0, 0, Instant::now());
        assert!(
            world
                .save_progress(WorldState {
                    elapsed_seconds: 1.0
                })
                .is_err()
        );
        world.advance_stream(p, 0, 0, 0, 0, Instant::now());
        assert!(world.storage_error.is_some());
        assert_eq!(world.stream_stats().reserved_bytes, 0);
        assert_eq!(world.stream_stats().io_in_flight, 0);
        assert_eq!(world.stream_stats().io_errors, 5);
        assert_eq!(world.loaded_count(), 0);
        assert_eq!(count(&world, false), 0);
        Ok(())
    }

    #[test]
    fn autosave_failure_is_reported_and_does_not_replace_last_good_time() -> Result<()> {
        let dir = Temp::new();
        let (mut world, _) = open(&dir.0)?;
        world.save_progress(WorldState {
            elapsed_seconds: 32.0,
        })?;
        world
            .database
            .as_ref()
            .unwrap()
            .storage
            .lock()
            .unwrap()
            .session
            .db
            .execute_batch("PRAGMA query_only=ON")?;
        world.autosave_progress(WorldState {
            elapsed_seconds: 33.0,
        })?;
        assert!(
            world
                .save_progress(WorldState {
                    elapsed_seconds: 34.0
                })
                .is_err()
        );
        world.advance_stream(ChunkPos::new(0, 0), 0, 0, 0, 0, Instant::now());
        assert!(
            world
                .autosave_error
                .as_deref()
                .unwrap()
                .contains("自动保存进度失败")
        );
        assert!(world.storage_error.is_none());
        {
            let db = world.database.as_ref().unwrap().storage.lock().unwrap();
            assert_eq!(db.session.header.progress.elapsed_seconds, 32.0);
            db.session.db.execute_batch("PRAGMA query_only=OFF")?;
        }
        world.save_progress(WorldState {
            elapsed_seconds: 35.0,
        })?;
        drop(world);
        assert_eq!(open(&dir.0)?.1, 35.0);
        Ok(())
    }

    #[test]
    fn wrong_world_definition_is_rejected() -> Result<()> {
        let dir = Temp::new();
        drop(open(&dir.0)?);
        assert!(
            World::open_saved(
                &dir.0,
                TerrainConfig::from_seed(11).with_height(512),
                MapKind::Natural
            )
            .is_err()
        );
        drop(open(&dir.0)?);
        Ok(())
    }
}
