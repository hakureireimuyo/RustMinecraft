use super::{Definition, Result, Session, Voxels, WorldState, surfaces};
use crate::world::{
    Chunk, ChunkPos, ChunkSlot, GenerationTarget, MapKind, SurfaceChunk, TerrainConfig, World,
    block, terrain::tile::TileKey,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, Weak},
};

pub(in crate::world) struct Runtime {
    storage: Arc<Mutex<Storage>>,
    pub(in crate::world) baked: Option<Arc<crate::world::ChunkStore>>,
}
#[derive(Clone)]
pub(in crate::world) struct ReaderHandle(Weak<Mutex<Storage>>);

pub(super) struct Storage {
    pub(super) session: Session,
    pub(super) cache: Option<rusqlite::Connection>,
    active: HashSet<ChunkPos>,
    live: HashMap<ChunkPos, Arc<SurfaceChunk>>,
    changed: HashSet<ChunkPos>,
    view: Option<(ChunkPos, i32, i32, bool)>,
}

impl Runtime {
    pub(in crate::world) fn reader(&self) -> ReaderHandle {
        ReaderHandle(Arc::downgrade(&self.storage))
    }

    pub(in crate::world) fn publish(&self, batch: &[(ChunkPos, &Chunk)]) -> Result<()> {
        let mut storage = self.storage.lock().map_err(|_| "世界会话锁损坏")?;
        let session = &mut storage.session;
        let mut chunks = batch
            .iter()
            .map(|&(p, c)| Voxels::generated(&session.header, p, c))
            .collect::<Result<Vec<_>>>()?;
        session.save_chunks(session.header.progress, &mut chunks)?;
        storage.changed.extend(batch.iter().map(|(p, _)| *p));
        Ok(())
    }

    pub(in crate::world) fn share(&self, p: ChunkPos, chunk: &Chunk) {
        self.storage
            .lock()
            .expect("世界会话锁损坏")
            .live
            .insert(p, chunk.shared_surface());
    }

    pub(in crate::world) fn update_active(
        &self,
        active: HashSet<ChunkPos>,
        view: (ChunkPos, i32, i32, bool),
    ) -> Vec<(ChunkPos, bool)> {
        let mut storage = self.storage.lock().expect("世界会话锁损坏");
        let old = std::mem::replace(&mut storage.active, active);
        storage.view = Some(view);
        let mut departed = Vec::new();
        for p in old {
            if !storage.active.contains(&p) {
                storage.live.remove(&p);
                departed.push((p, storage.changed.remove(&p)));
            }
        }
        departed
    }
}

impl ReaderHandle {
    pub(in crate::world) fn load(
        &self,
        p: ChunkPos,
        target: GenerationTarget,
    ) -> Result<Option<ChunkSlot>> {
        let owner = self.0.upgrade().ok_or("世界会话已关闭")?;
        let storage = owner.lock().map_err(|_| "世界会话锁损坏")?;
        match target {
            GenerationTarget::Full => {
                let data = storage.session.load(p)?;
                drop(storage);
                drop(owner);
                data.map(|v| Ok(ChunkSlot::Full(Box::new(v.into_chunk(None)?))))
                    .transpose()
            }
            GenerationTarget::Surface(step) => Ok(storage
                .surface(p, step)?
                .map(|s| ChunkSlot::Surface(Box::new(s)))),
        }
    }

    pub(in crate::world) fn tile(
        &self,
        key: TileKey,
    ) -> Result<HashMap<ChunkPos, Arc<SurfaceChunk>>> {
        let owner = self.0.upgrade().ok_or("世界会话已关闭")?;
        let storage = owner.lock().map_err(|_| "世界会话锁损坏")?;
        let positions = storage.samples(key)?;
        drop(storage);
        drop(owner);
        let mut pages = HashMap::new();
        for p in positions {
            let owner = self.0.upgrade().ok_or("世界会话已关闭")?;
            let storage = owner.lock().map_err(|_| "世界会话锁损坏")?;
            if let Some(surface) = storage.live.get(&p) {
                pages.insert(p, surface.clone());
                continue;
            }
            let mut step = surfaces::tile_step(key);
            if let Some((center, detail, load, approximate)) = storage.view {
                step = World::limit_tile_step(p, center, detail, load, approximate, step);
            }
            if let Some(surface) = storage.surface(p, step)? {
                pages.insert(p, Arc::new(surface));
            }
        }
        Ok(pages)
    }
}

impl World {
    pub(crate) fn open_saved(
        dir: &Path,
        config: TerrainConfig,
        kind: MapKind,
    ) -> Result<(Self, f32)> {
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
        std::fs::create_dir_all(dir)?;
        let path = dir.join("world.sqlite");
        let create = !path.try_exists()?;
        if create && dir.join("state.bin").try_exists()? {
            return Err(format!(
                "{} 是旧版时间存档，请先备份并移走 state.bin 后再创建新世界库",
                dir.display()
            )
            .into());
        }
        let session = Session::open(&path, create.then(|| definition.clone()))?;
        if session.header.definition != definition {
            return Err("世界生成参数与数据库不一致，请恢复原参数或另建世界".into());
        }
        let elapsed = session.header.progress.elapsed_seconds;
        let cache = surfaces::open(&dir.join("cache.sqlite"))
            .map_err(|e| log::warn!("远景缓存不可用: {e}"))
            .ok();
        let baked = kind
            .algorithm()
            .and_then(|algorithm| {
                crate::world::ChunkStore::baked(
                    dir,
                    crate::world::CacheKey::from_terrain(&config, algorithm),
                )
            })
            .map(Arc::new);
        let runtime = Runtime {
            storage: Arc::new(Mutex::new(Storage {
                session,
                cache,
                active: HashSet::new(),
                live: HashMap::new(),
                changed: HashSet::new(),
                view: None,
            })),
            baked,
        };
        let mut world = Self::with_map(config, kind);
        world.tiles.database = Some(runtime.reader());
        world.database = Some(runtime);
        Ok((world, elapsed))
    }

    pub(crate) fn save_progress(&self, state: WorldState) -> Result<()> {
        let db = self.database.as_ref().ok_or("临时世界不存档")?;
        db.storage
            .lock()
            .map_err(|_| "世界会话锁损坏")?
            .session
            .save(state)
    }

    pub(crate) fn set_block(&mut self, point: [i32; 3], id: block::BlockId) -> Result<bool> {
        let [x, _, z] = point;
        let pos = ChunkPos::from_block(x, z);
        let db = self.database.as_ref().ok_or("TEMPORARY WORLD")?;
        let old = self.chunk(pos).ok_or("CHUNK NOT ACTIVE")?;
        let mut storage = db.storage.lock().map_err(|_| "世界会话锁损坏")?;
        if !storage.active.contains(&pos) {
            return Err("CHUNK NOT ACTIVE".into());
        }
        let session = &mut storage.session;
        let mut data = session.load(pos)?.ok_or("活动区块缺失")?;
        if !data.set(point, id)? {
            return Ok(false);
        }
        let columns = [(ChunkPos::local_x(x), ChunkPos::local_z(z))]
            .into_iter()
            .collect();
        let chunk = data.clone().into_chunk(Some((old, &columns)))?;
        session.save_chunks(session.header.progress, std::slice::from_mut(&mut data))?;
        storage.changed.insert(pos);
        drop(storage);
        self.install_slot(pos, ChunkSlot::Full(Box::new(chunk)));
        self.edited.push(pos);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::database::tests::Temp;
    use std::time::{Duration, Instant};

    fn open(dir: &Path) -> Result<(World, f32)> {
        World::open_saved(
            dir,
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::GenerationLod,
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
                .query_row("SELECT count(*) FROM surface_pages", [], |r| r.get(0))
                .unwrap()
        } else {
            db.session
                .db
                .query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))
                .unwrap()
        }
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
        assert!(world.set_block(point, block::GLOWSTONE)?);
        assert!(!world.set_block(point, block::GLOWSTONE)?);
        assert_eq!(world.block_at(0, 511, 0), block::GLOWSTONE);
        assert!(advance(&mut world, pos).contains(&pos));
        assert_eq!(world.tile_summary(tile)?.height_grid[0], 512);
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
        assert_eq!(count(&world, true), 3 * fine);
        assert_eq!(count(&world, false), records);
        world.save_progress(WorldState {
            elapsed_seconds: 123.0,
        })?;
        drop(world);
        let (mut world, time) = open(&dir.0)?;
        assert_eq!(time, 123.0);
        assert_eq!(world.tile_summary(tile)?.height_grid[0], 512);
        advance(&mut world, pos);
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
            .execute("UPDATE surface_pages SET payload=x'00'", [])?;
        assert_eq!(world.tile_summary(tile)?, actual);
        assert_eq!(count(&world, false), 1);
        Ok(())
    }

    #[test]
    fn legacy_progress_and_wrong_world_definition_are_preserved() -> Result<()> {
        let dir = Temp::new();
        let legacy = dir.0.join("state.bin");
        std::fs::write(&legacy, b"old")?;
        assert!(open(&dir.0).is_err());
        assert_eq!(std::fs::read(&legacy)?, b"old");
        assert!(!dir.0.join("world.sqlite").exists());
        std::fs::remove_file(legacy)?;
        drop(open(&dir.0)?);
        assert!(
            World::open_saved(
                &dir.0,
                TerrainConfig::from_seed(11).with_height(512),
                MapKind::GenerationLod
            )
            .is_err()
        );
        drop(open(&dir.0)?);
        Ok(())
    }
}
