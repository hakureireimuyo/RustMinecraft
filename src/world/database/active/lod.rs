//! Demand-driven real geometry. Procedural samples are only used for display.
use super::super::chunks::MAX_DEPTH;
use super::{ActiveWorld, ChunkPos, HashMap, Result, Voxels};
use crate::world::{source::TerrainSource, surface::SolidSpan};
use mesh::{Mesh, Quad};
use store::Source;
mod mesh;
mod store;
mod tests;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
struct Node {
    p: ChunkPos,
    depth: u32,
}
impl Node {
    fn new(p: ChunkPos, level: u32) -> Result<Self> {
        let depth = level.checked_sub(2).ok_or("LOD 1 直接读取体素")?;
        if depth > MAX_DEPTH {
            return Err("LOD 超出空间索引".into());
        }
        p.checked_origin().ok_or("区块越界")?;
        Ok(Self::aligned(p, depth))
    }
    fn aligned(p: ChunkPos, depth: u32) -> Self {
        let size = 1 << depth;
        Self {
            p: ChunkPos::new(p.x.div_euclid(size) * size, p.z.div_euclid(size) * size),
            depth,
        }
    }
    fn side(self) -> u16 {
        16 << self.depth
    }
    fn contains(self, p: ChunkPos) -> bool {
        let span = 1 << self.depth;
        (0..span).contains(&(p.x - self.p.x)) && (0..span).contains(&(p.z - self.p.z))
    }
}
#[derive(Default)]
pub(super) struct Cache {
    db: Option<rusqlite::Connection>,
    dirty: std::collections::HashSet<Node>,
    pending: HashMap<Node, Mesh>,
    builds: Vec<Node>,
    reads: usize,
    probes: usize,
    errors: usize,
}
impl Cache {
    // Only invalidate metadata. No geometry or cache I/O during an edit.
    pub(super) fn changed(&mut self, p: ChunkPos) {
        for depth in 0..=MAX_DEPTH {
            let key = Node::aligned(p, depth);
            self.dirty.insert(key);
            self.pending.remove(&key);
        }
    }
    fn write(&mut self, k: Node, source: Source, mesh: &Mesh) {
        if let Some(db) = &self.db
            && store::put(db, k, source, mesh).is_err()
        {
            self.errors += 1;
        }
    }
}
impl ActiveWorld {
    fn source(&self, k: Node) -> Result<Option<Source>> {
        let (epoch, revision) = self.session.source_revision(k.p, k.depth)?;
        Ok(revision.map(|revision| Source {
            world: self.session.header.id,
            epoch,
            revision,
        }))
    }
    // Before dirty flags are cleared, promote only results computed from the
    // exact batch just committed. A newly generated sibling changes coverage.
    pub(super) fn commit_lod(&mut self, fresh: &[Voxels]) {
        self.lod.dirty.clear();
        for (k, mesh) in std::mem::take(&mut self.lod.pending) {
            if fresh.iter().any(|v| k.contains(v.pos)) {
                continue;
            }
            match self.source(k) {
                Ok(Some(source)) => self.lod.write(k, source, &mesh),
                _ => self.lod.errors += 1,
            }
        }
    }
    fn real_mesh(&mut self, p: ChunkPos, level: u32) -> Result<Option<Mesh>> {
        let k = Node::new(p, level)?;
        if self.lod.db.is_none() {
            match store::open(&self.session.path.with_file_name("cache.sqlite")) {
                Ok(db) => self.lod.db = Some(db),
                Err(_) => self.lod.errors += 1,
            }
        }
        self.resolve(k)
    }
    fn resolve(&mut self, k: Node) -> Result<Option<Mesh>> {
        self.lod.probes += 1;
        let Some(source) = self.source(k)? else {
            return Ok(None);
        };
        let pending = self.lod.dirty.contains(&k);
        if pending {
            if let Some(mesh) = self.lod.pending.get(&k) {
                return Ok(Some(mesh.clone()));
            }
        } else if let Some(db) = &self.lod.db {
            match store::get(db, k, source, self.world.height() as u16) {
                Ok(Some(mesh)) => return Ok(Some(mesh)),
                Ok(None) => (),
                Err(_) => self.lod.errors += 1,
            }
        }
        let mesh = if k.depth == 0 {
            if let Some(chunk) = self.world.chunk(k.p) {
                mesh::extract(chunk, self.world.height())
            } else {
                self.lod.reads += 1;
                let chunk = self
                    .session
                    .load(k.p)?
                    .ok_or("索引存在但正式区块缺失")?
                    .into_chunk(None)?;
                mesh::extract(&chunk, self.world.height())
            }
        } else {
            let half = k.side() / 2;
            let mut children = Vec::new();
            for z in [0, half] {
                for x in [0, half] {
                    let p = ChunkPos::new(k.p.x + i32::from(x / 16), k.p.z + i32::from(z / 16));
                    if let Some(child) = self.resolve(Node {
                        p,
                        depth: k.depth - 1,
                    })? {
                        children.push(([x, 0, z], child));
                    }
                }
            }
            if children.is_empty() {
                return Err("空间索引缺少子节点".into());
            }
            mesh::combine(half, children)
        };
        self.lod.builds.push(k);
        if pending {
            self.lod.pending.insert(k, mesh.clone());
        } else {
            self.lod.write(k, source, &mesh);
        }
        Ok(Some(mesh))
    }
    // A known empty chunk suppresses the procedural column as well.
    fn procedural_column(&self, x: i32, z: i32, level: u32) -> Result<Option<Vec<SolidSpan>>> {
        let p = ChunkPos::from_block(x, z);
        let k = Node::new(p, level)?;
        if self.session.source_revision(p, 0)?.1.is_some() {
            return Ok(None);
        }
        let mut spans = vec![];
        match self.world.terrain.as_ref() {
            TerrainSource::Generated { terrain, .. } => {
                terrain.sample_far_column(x as f32, z as f32, 1 << k.depth, &mut spans);
            }
            TerrainSource::Superflat { .. } => spans.push(crate::world::source::FLAT),
            TerrainSource::Stored { scene, .. } => spans.extend_from_slice(scene.column(x, z)),
        }
        Ok(Some(spans))
    }
}
