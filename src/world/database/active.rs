//! Synchronous residency path for the database prototype. Only World owns live blocks.
use super::{Definition, Result, Session, Voxels, WorldState};
use crate::world::{
    ChunkSlot, MapKind, World, block::BlockId, coords::ChunkPos, mesher, terrain::TerrainConfig,
};
use mc_voxel::CubeBlocks;
use std::collections::{BTreeSet, HashMap, HashSet};
mod lod;
mod tests;

#[derive(Clone, Copy)]
struct Region {
    center: ChunkPos,
    radius: u16,
}
impl Region {
    fn around_player([x, z]: [i32; 2], radius: u16) -> Self {
        Self {
            center: ChunkPos::from_block(x, z),
            radius,
        }
    }

    fn positions(self) -> Result<impl Iterator<Item = ChunkPos>> {
        let r = i32::from(self.radius);
        let ChunkPos { x, z } = self.center;
        for d in [-r, r] {
            ChunkPos::new(
                x.checked_add(d).ok_or("区域越界")?,
                z.checked_add(d).ok_or("区域越界")?,
            )
            .checked_origin()
            .ok_or("区域越界")?;
        }
        Ok((z - r..=z + r).flat_map(move |z| (x - r..=x + r).map(move |x| ChunkPos::new(x, z))))
    }
}

struct Resident {
    revision: i64,
    dirty: BTreeSet<usize>,
    stamp: u64,
}
struct ActiveWorld {
    session: Session,
    world: World,
    requested: HashSet<ChunkPos>,
    resident: HashMap<ChunkPos, Resident>,
    lod: lod::Cache,
    stamp: u64,
}

impl ActiveWorld {
    fn new(session: Session) -> Result<Self> {
        let (config, kind) = match &session.header.definition {
            Definition::Terrain {
                seed,
                algorithm,
                height,
                biome,
                persistence,
                wobble,
            } => {
                let mut cfg = TerrainConfig::from_seed(*seed)
                    .with_height(*height as usize)
                    .with_biome(*biome);
                cfg.persistence = *persistence;
                cfg.wobble = *wobble;
                (cfg, algorithm.map_kind())
            }
            Definition::Scene { name, height, .. } => (
                TerrainConfig::from_seed(0).with_height(*height as usize),
                MapKind::scene_named(name)?,
            ),
        };
        Ok(Self {
            session,
            world: World::with_map(config, kind),
            requested: HashSet::new(),
            resident: HashMap::new(),
            lod: lod::Cache::default(),
            stamp: 0,
        })
    }
    fn active(&self, p: ChunkPos) -> bool {
        self.requested.contains(&p) && self.resident.contains_key(&p)
    }
    fn block(&self, [x, y, z]: [i32; 3]) -> Option<BlockId> {
        self.active(ChunkPos::from_block(x, z))
            .then(|| self.world.block_at(x, y, z))
    }
    fn occupied(&self, feet: glam::Vec3, height: f32) -> Option<bool> {
        let (lo, hi) = crate::player::occupancy_bounds(feet, height);
        for z in lo.z..hi.z {
            for x in lo.x..hi.x {
                if !self.active(ChunkPos::from_block(x, z)) {
                    return None;
                }
            }
        }
        Some(crate::player::occupied(&self.world, feet, height))
    }
    fn tick(&self, mut update: impl FnMut(ChunkPos)) {
        for &p in &self.requested {
            if self.active(p) {
                update(p);
            }
        }
    }
    // A snapshot also depends on all eight neighbors, including diagonal AO samples.
    fn mesh_stamp(&self, p: ChunkPos) -> Option<u64> {
        let mut latest = 0;
        for z in p.z - 1..=p.z + 1 {
            for x in p.x - 1..=p.x + 1 {
                let q = ChunkPos::new(x, z);
                if !self.active(q) {
                    return None;
                }
                latest = latest.max(self.resident[&q].stamp);
            }
        }
        Some(latest)
    }
    fn snapshot(&self, p: ChunkPos, origin: [i32; 3]) -> Option<(u64, mesher::MeshSnapshot)> {
        Some((
            self.mesh_stamp(p)?,
            mesher::snapshot(&self.world, p, origin, 1)?,
        ))
    }
    fn accept_mesh(
        &self,
        p: ChunkPos,
        stamp: u64,
        mesh: mesher::MeshData,
    ) -> Option<mesher::MeshData> {
        (self.mesh_stamp(p) == Some(stamp)).then_some(mesh)
    }
    fn save(&mut self, progress: WorldState) -> Result<()> {
        self.persist(progress, &mut vec![])
    }
    fn persist(&mut self, progress: WorldState, batch: &mut Vec<Voxels>) -> Result<()> {
        let fresh_count = batch.len();
        for (&pos, meta) in &self.resident {
            if meta.dirty.is_empty() {
                continue;
            }
            let mut v = Voxels::empty(&self.session.header, pos)?;
            v.revision = Some(meta.revision);
            let col = self.world.chunk(pos).unwrap().sections();
            for &sy in &meta.dirty {
                v.cubes.insert(
                    sy,
                    col.cube(sy)
                        .cloned()
                        .unwrap_or(CubeBlocks::uniform(crate::world::block::AIR)),
                );
                v.dirty.insert(sy);
            }
            batch.push(v);
        }
        self.session.save_chunks(progress, batch)?;
        self.commit_lod(&batch[..fresh_count]);
        for v in batch.drain(fresh_count..) {
            let meta = self.resident.get_mut(&v.pos).unwrap();
            meta.revision = v.revision.unwrap();
            meta.dirty.clear();
        }
        Ok(())
    }
    fn reconcile(&mut self, regions: &[Region], progress: WorldState) -> Result<(usize, usize)> {
        let mut wanted = HashSet::new();
        for region in regions {
            wanted.extend(region.positions()?);
        }
        self.requested = wanted;
        let leaving: Vec<_> = self
            .resident
            .keys()
            .filter(|p| !self.requested.contains(p))
            .copied()
            .collect();
        let mut loaded = vec![];
        let mut fresh = vec![];
        for &p in &self.requested {
            if self.resident.contains_key(&p) {
                continue;
            }
            match self.session.load(p)? {
                Some(v) => loaded.push(v),
                None => fresh.push(Voxels::generated(
                    &self.session.header,
                    p,
                    &self.world.terrain.generate_chunk(p),
                )?),
            }
        }
        let counts = (loaded.len(), fresh.len());
        // The new request already freezes departing chunks. Release them only after
        // new terrain, pending edits and progress have committed together.
        if !fresh.is_empty() || leaving.iter().any(|p| !self.resident[p].dirty.is_empty()) {
            self.persist(progress, &mut fresh)?;
        }
        for p in leaving {
            self.world.remove_slot(p);
            self.resident.remove(&p);
        }
        for v in loaded.into_iter().chain(fresh) {
            let pos = v.pos;
            let revision = v.revision.unwrap();
            let chunk = v.into_chunk(None)?;
            self.stamp += 1;
            self.world
                .install_slot(pos, ChunkSlot::Full(Box::new(chunk)));
            self.resident.insert(
                pos,
                Resident {
                    revision,
                    dirty: BTreeSet::new(),
                    stamp: self.stamp,
                },
            );
        }
        Ok(counts)
    }
    fn edit(&mut self, edits: &[([i32; 3], BlockId)]) -> Result<()> {
        use mc_content::block::StateId;
        use mc_simulation::{Intent, ReadError};
        // This test host batches edits. Later operations see the preceding plans.
        let mut staged = std::collections::BTreeMap::new();
        for &(cell, id) in edits {
            let state = StateId::default_for(id).ok_or("未知方块")?;
            let changes = mc_simulation::plan(Intent::Set { cell, state }, |p @ [x, y, z]| {
                if !self.active(ChunkPos::from_block(x, z)) {
                    return Err(ReadError::Unavailable);
                }
                staged
                    .get(&p)
                    .copied()
                    .or_else(|| self.world.state_at(x, y, z))
                    .ok_or(ReadError::OutOfBounds)
            })
            .map_err(|e| format!("编辑失败 {cell:?} {e:?}"))?;
            staged.extend(changes.into_iter().map(|c| (c.cell, c.after)));
        }
        let mut pending = HashMap::new();
        for (p, state) in staged {
            let pos = ChunkPos::from_block(p[0], p[2]);
            let (voxels, columns) = match pending.entry(pos) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let mut v = Voxels::generated(
                        &self.session.header,
                        pos,
                        self.world.chunk(pos).unwrap(),
                    )?;
                    v.dirty.clear();
                    entry.insert((v, BTreeSet::new()))
                }
            };
            if voxels.set_state(p, state)? {
                columns.insert((ChunkPos::local_x(p[0]), ChunkPos::local_z(p[2])));
            }
        }
        let mut ready = vec![];
        for (pos, (v, columns)) in pending {
            if !v.dirty.is_empty() {
                let dirty = v.dirty.clone();
                ready.push((
                    pos,
                    dirty,
                    v.into_chunk(Some((self.world.chunk(pos).unwrap(), &columns)))?,
                ));
            }
        }
        for (pos, dirty, chunk) in ready {
            self.stamp += 1;
            let meta = self.resident.get_mut(&pos).unwrap();
            meta.dirty.extend(dirty);
            meta.stamp = self.stamp;
            self.lod.changed(pos);
            self.world
                .install_slot(pos, ChunkSlot::Full(Box::new(chunk)));
        }
        Ok(())
    }
}
