//! Horizontal faces in node-local sample units. Walls depend on the visible neighbours.
mod leaf;
use super::{
    ChunkPos, HashMap, HashSet, ReaderHandle, Result, Storage, SurfaceChunk, TileKey, World, block,
};
use crate::world::{
    ColumnStep,
    binary::{Reader, Writer},
    block::BlockId,
    surface::{SolidSpan, Surface},
};
use leaf::Leaf;
use rusqlite::params;

const N: usize = crate::world::coords::GENERATION_PAGE_X;
const LAYERS: usize = crate::world::terrain::tile::MAX_GRID_LAYERS;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Faces {
    lo: u16,
    hi: u16,
    top: BlockId,
    bottom: BlockId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::world) struct Patch {
    pub x: u8,
    pub z: u8,
    pub end_x: u8,
    pub end_z: u8,
    faces: Faces,
}
impl Patch {
    pub(in crate::world) fn planes(self) -> (u16, u16, BlockId, BlockId) {
        let f = self.faces;
        (f.lo, f.hi, f.top, f.bottom)
    }
}
type Grid = Vec<Vec<Faces>>;
fn merge(mut grid: Grid) -> Vec<Patch> {
    let mut out = vec![];
    for i in 0..N * N {
        let (x, z) = (i % N, i / N);
        while !grid[i].is_empty() {
            let faces = grid[i][0];
            let mut end_x = x + 1;
            while end_x < N && grid[z * N + end_x].first() == Some(&faces) {
                end_x += 1;
            }
            let mut end_z = z + 1;
            while end_z < N && (x..end_x).all(|a| grid[end_z * N + a].first() == Some(&faces)) {
                end_z += 1;
            }
            for b in z..end_z {
                for a in x..end_x {
                    grid[b * N + a].remove(0);
                }
            }
            out.push(Patch {
                x: x as u8,
                z: z as u8,
                end_x: end_x as u8,
                end_z: end_z as u8,
                faces,
            });
        }
    }
    out
}

fn reduce(grid: &mut Grid, child: &[Patch], dx: usize, dz: usize) {
    // Parent sample origins coincide with even child coordinates.
    for p in child {
        for z in p.z.div_ceil(2)..p.end_z.div_ceil(2) {
            for x in p.x.div_ceil(2)..p.end_x.div_ceil(2) {
                grid[(dz * N / 2 + z as usize) * N + dx * N / 2 + x as usize].push(p.faces);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Node {
    p: ChunkPos,
    depth: u32,
}
impl Node {
    fn at(p: ChunkPos, depth: u32) -> Self {
        let side = 1 << depth;
        Self {
            p: ChunkPos::new(p.x.div_euclid(side) * side, p.z.div_euclid(side) * side),
            depth,
        }
    }
}

#[derive(Default)]
pub(in crate::world) struct TileInput {
    pub known: HashSet<ChunkPos>,
    samples: HashMap<(i32, i32), Vec<SolidSpan>>,
    pub patches: Vec<Patch>,
}
impl TileInput {
    pub(in crate::world) fn sample(&self, x: i32, z: i32, out: &mut Vec<SolidSpan>) -> bool {
        if !self.known.contains(&ChunkPos::from_block(x, z)) {
            return false;
        }
        out.clear();
        if let Some(column) = self.samples.get(&(x, z)) {
            out.extend_from_slice(column);
        }
        true
    }
    fn project(&mut self, key: TileKey, node: Node, mesh: Vec<Patch>) {
        let [ox, oz] = key.origin();
        let (nx, nz) = node.p.origin();
        let step = key.sample_step();
        let probe = (step / 2).max(1);
        let width = key.width_blocks();
        for mut p in mesh {
            let bound = |base: i32, v: u8| base + (i32::from(v) << node.depth);
            let (x, z) = (bound(nx - ox, p.x), bound(nz - oz, p.z));
            let (ex, ez) = (bound(nx - ox, p.end_x), bound(nz - oz, p.end_z));
            let ceil = |n: i32, s: i32| (n + s - 1) / s;
            for b in ceil(z, probe)..ceil(ez, probe).min(width / probe + 1) {
                for a in ceil(x, probe)..ceil(ex, probe).min(width / probe + 1) {
                    self.samples
                        .entry((ox + a * probe, oz + b * probe))
                        .or_default()
                        .push(SolidSpan {
                            start: p.faces.lo,
                            end: p.faces.hi,
                            base: p.faces.top,
                            surface: Surface::Bare,
                        });
                }
            }
            p.x = ceil(x, step) as u8;
            p.z = ceil(z, step) as u8;
            p.end_x = ceil(ex.min(width), step) as u8;
            p.end_z = ceil(ez.min(width), step) as u8;
            if p.x < p.end_x && p.z < p.end_z {
                self.patches.push(p);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Source {
    world: [u8; 16],
    epoch: i64,
    revision: i64,
}
impl Storage {
    fn source(&self, k: Node) -> Result<Option<Source>> {
        let (epoch, revision) = self.session.source_revision(k.p, k.depth)?;
        Ok(revision.map(|revision| Source {
            world: self.session.header.id,
            epoch,
            revision,
        }))
    }
}

fn checksum(k: Node, s: Source, data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(&s.world);
    crc.update(&s.epoch.to_le_bytes());
    crc.update(&s.revision.to_le_bytes());
    crc.update(&k.p.x.to_le_bytes());
    crc.update(&k.p.z.to_le_bytes());
    crc.update(&k.depth.to_le_bytes());
    crc.update(data);
    crc.sum()
}

fn encode(mesh: &[Patch]) -> Result<Vec<u8>> {
    let mut w = Writer::new(16 + mesh.len() * 24);
    w.bytes(b"MLPT");
    w.u16(1);
    w.u16(mesh.len().try_into()?);
    for p in mesh {
        w.bytes(&[p.x, p.z, p.end_x, p.end_z]);
        w.u16(p.faces.lo);
        w.u16(p.faces.hi);
        for id in [p.faces.top, p.faces.bottom] {
            let name = block::info(id).name.as_bytes();
            w.u8(name.len().try_into()?);
            w.bytes(name);
        }
    }
    Ok(w.finish())
}

fn decode(bytes: &[u8], height: usize) -> Result<Vec<Patch>> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"MLPT" || r.u16()? != 1 {
        return Err("未知表面网格格式".into());
    }
    let n = r.u16()? as usize;
    if n > N * N * LAYERS {
        return Err("表面网格过大".into());
    }
    let mut seen = [(0u16, 0usize); N * N];
    let mut mesh = Vec::with_capacity(n);
    for _ in 0..n {
        let (x, z, end_x, end_z) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        let (lo, hi) = (r.u16()?, r.u16()?);
        if x >= end_x
            || z >= end_z
            || end_x as usize > N
            || end_z as usize > N
            || lo >= hi
            || hi as usize > height
        {
            return Err("表面网格越界".into());
        }
        for b in z..end_z {
            for a in x..end_x {
                let (last, count) = &mut seen[b as usize * N + a as usize];
                if lo < *last || *count >= LAYERS {
                    return Err("表面网格重叠或超层".into());
                }
                *last = hi;
                *count += 1;
            }
        }
        let mut material = || -> Result<BlockId> {
            let len = r.u8()? as usize;
            Ok(block::id_named(std::str::from_utf8(r.take(len)?)?)
                .filter(|&id| id != block::AIR)
                .ok_or("非法表面材质")?)
        };
        mesh.push(Patch {
            x,
            z,
            end_x,
            end_z,
            faces: Faces {
                lo,
                hi,
                top: material()?,
                bottom: material()?,
            },
        });
    }
    r.finish()?;
    Ok(mesh)
}

fn read_cache(db: &rusqlite::Connection, k: Node, s: Source) -> Option<(Vec<u8>, u32)> {
    // Eight header bytes and at most two length-prefixed names per pair of faces.
    const MESH_LIMIT: usize = 8 + N * N * LAYERS * (8 + 2 * 256);
    let limit = if k.depth == 0 {
        16 * 1024 * 1024
    } else {
        MESH_LIMIT
    };
    db.query_row(
        "SELECT payload,checksum FROM lod_patches WHERE cx=? AND cz=? AND depth=?
         AND world=? AND epoch=? AND revision=? AND length(payload)<=?",
        params![k.p.x, k.p.z, k.depth, s.world, s.epoch, s.revision, limit],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

struct Snapshot {
    source: Source,
    height: usize,
    bytes: Option<Vec<u8>>,
}

impl ReaderHandle {
    fn snapshot(&self, k: Node) -> Result<Option<Snapshot>> {
        let Some((source, height, cached)) = self.access(|db| {
            let Some(source) = db.source(k)? else {
                return Ok(None);
            };
            let cached = db.cache.as_ref().and_then(|c| read_cache(c, k, source));
            Ok(Some((
                source,
                db.session.header.definition.layers() * N,
                cached,
            )))
        })?
        else {
            return Ok(None);
        };
        let bytes =
            cached.and_then(|(bytes, crc)| (crc == checksum(k, source, &bytes)).then_some(bytes));
        Ok(Some(Snapshot {
            source,
            height,
            bytes,
        }))
    }

    pub(super) fn sample_leaf(
        &self,
        p: ChunkPos,
        step: ColumnStep,
    ) -> Result<Option<SurfaceChunk>> {
        Ok(self.leaf(p)?.map(|leaf| leaf.sample(step)))
    }

    fn leaf(&self, p: ChunkPos) -> Result<Option<Leaf>> {
        {
            let region = self.region.lock().map_err(|_| "活动区锁损坏")?;
            if region.active.contains(&p)
                && let Some(surface) = region.live.get(&p).and_then(|s| s.upgrade())
            {
                drop(region);
                return Leaf::from_surface(&surface).map(Some);
            }
        }
        // Coalesce concurrent near and far misses without holding the session mutex.
        let stripe =
            (p.x as usize).wrapping_add((p.z as usize).wrapping_mul(17)) % self.leaf_locks.len();
        let _guard = self.leaf_locks[stripe].lock().map_err(|_| "叶节点锁损坏")?;
        let k = Node::at(p, 0);
        let Some(snapshot) = self.snapshot(k)? else {
            return Ok(None);
        };
        if let Some(bytes) = snapshot.bytes
            && let Ok(leaf) = Leaf::decode(&bytes, snapshot.height)
        {
            crate::runtime_log::LEAF_HIT.hit();
            #[cfg(test)]
            self.metrics.lookup(true, true);
            return Ok(Some(leaf));
        }
        let (live, active) = {
            let region = self.region.lock().map_err(|_| "活动区锁损坏")?;
            (
                region.live.get(&p).and_then(|surface| surface.upgrade()),
                region.active.contains(&p),
            )
        };
        crate::runtime_log::LEAF_MISS.hit();
        #[cfg(test)]
        self.metrics.lookup(true, false);
        let leaf = if let Some(surface) = live {
            Leaf::from_surface(&surface)?
        } else {
            let v = self
                .access(|db| db.session.load(p))?
                .ok_or("表面来源缺失")?;
            Leaf::from_surface(&v.surface(None)?)?
        };
        if !active {
            self.store(k, snapshot.source, leaf.encode()?)?;
        }
        Ok(Some(leaf))
    }

    fn visit(&self, k: Node, build: &mut TileBuild) -> Result<Option<Vec<Patch>>> {
        if k.depth == 0 {
            return Ok(Some(
                self.leaf(k.p)?.map_or_else(Vec::new, |leaf| leaf.mesh()),
            ));
        }
        let Some(snapshot) = self.snapshot(k)? else {
            return Ok(Some(vec![]));
        };
        if let Some(bytes) = snapshot.bytes
            && let Ok(mesh) = decode(&bytes, snapshot.height)
        {
            crate::runtime_log::PARENT_HIT.hit();
            #[cfg(test)]
            self.metrics.lookup(false, true);
            return Ok(Some(mesh));
        }
        crate::runtime_log::PARENT_MISS.hit();
        #[cfg(test)]
        self.metrics.lookup(false, false);
        build.parents.push(vec![vec![]; N * N]);
        build.pending.push(Task::Merge(k, snapshot.source));
        let depth = k.depth - 1;
        for child in (0..4).rev() {
            let p = ChunkPos::new(
                k.p.x + ((child % 2) << depth),
                k.p.z + ((child / 2) << depth),
            );
            build.pending.push(Task::Visit(Node { p, depth }));
        }
        Ok(None)
    }

    fn store(&self, k: Node, s: Source, bytes: Vec<u8>) -> Result<()> {
        let crc = checksum(k, s, &bytes);
        self.access(|db| {
            if db.source(k)? == Some(s)
                && let Some(cache) = &db.cache
                && let Err(e) = cache.execute(
                    "INSERT OR REPLACE INTO lod_patches VALUES(?,?,?,?,?,?,?,?)",
                    params![
                        k.p.x, k.p.z, k.depth, s.world, s.epoch, s.revision, crc, bytes
                    ],
                )
            {
                log::warn!("表面网格缓存写入失败: {e}");
            }
            Ok(())
        })
    }

    pub(in crate::world) fn plan_tile(&self, key: TileKey) -> Result<TileBuild> {
        let positions = self.access(|db| db.samples(key))?;
        let mut build = TileBuild::default();
        if positions.is_empty() {
            return Ok(build);
        }
        let depth = u32::from(key.level.saturating_sub(1));
        let [ox, oz] = key.origin();
        let width = key.width_blocks();
        let region = self.region.lock().map_err(|_| "活动区锁损坏")?;
        let view = region.view;
        let mut active = HashSet::new();
        for &p in &region.active {
            let (x, z) = p.origin();
            if (ox..=ox + width).contains(&x) && (oz..=oz + width).contains(&z) {
                for d in 1..=depth {
                    active.insert(Node::at(p, d));
                }
            }
        }
        drop(region);
        let mut visited = HashSet::new();
        for p in positions {
            build.input.known.insert(p);
            // Shared edges need one line, never build an adjacent subtree for that line.
            let (x, z) = p.origin();
            let mut d = if x >= ox + width || z >= oz + width {
                0
            } else {
                depth
            };
            let k = loop {
                let k = Node::at(p, d);
                if d == 0 {
                    break k;
                }
                if active.contains(&k) {
                    d -= 1;
                    continue;
                }
                if let Some((center, detail, load, approximate)) = view {
                    let end = (1 << d) - 1;
                    let closest = ChunkPos::new(
                        center.x.clamp(k.p.x, k.p.x + end),
                        center.z.clamp(k.p.z, k.p.z + end),
                    );
                    if World::limit_tile_depth(closest, center, detail, load, approximate, d) < d {
                        d -= 1;
                        continue;
                    }
                }
                break k;
            };
            if visited.insert(k) {
                build.pending.push(Task::Visit(k));
            }
        }
        build.pending.reverse();
        Ok(build)
    }

    pub(in crate::world) fn tile(&self, key: TileKey) -> Result<TileInput> {
        let mut build = self.plan_tile(key)?;
        while !build.advance(self, key, usize::MAX, || false)? {}
        Ok(build.input)
    }
}

// A depth-first traversal holds one partly reduced grid per ancestor. No session
// lock, connection or live chunk is retained while waiting for another frame.
enum Task {
    Visit(Node),
    Merge(Node, Source),
}

#[derive(Default)]
pub(in crate::world) struct TileBuild {
    pending: Vec<Task>,
    parents: Vec<Grid>,
    pub input: TileInput,
}

impl TileBuild {
    pub(in crate::world) fn advance(
        &mut self,
        db: &ReaderHandle,
        key: TileKey,
        limit: usize,
        mut should_yield: impl FnMut() -> bool,
    ) -> Result<bool> {
        for _ in 0..limit {
            let Some(task) = self.pending.pop() else {
                return Ok(true);
            };
            let result = match task {
                Task::Visit(k) => db.visit(k, self)?.map(|mesh| (k, mesh)),
                Task::Merge(k, source) => {
                    let mesh = merge(self.parents.pop().expect("父网格与合并任务成对创建"));
                    db.store(k, source, encode(&mesh)?)?;
                    Some((k, mesh))
                }
            };
            if let Some((k, mesh)) = result {
                if let Some(grid) = self.parents.last_mut() {
                    let quadrant = |v: i32| ((v >> k.depth) & 1) as usize;
                    reduce(grid, &mesh, quadrant(k.p.x), quadrant(k.p.z));
                } else {
                    self.input.project(key, k, mesh);
                }
            }
            if should_yield() {
                break;
            }
        }
        Ok(self.pending.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_codec_checks_bounds_overlap_and_layers() -> Result<()> {
        let mut grid = vec![vec![]; N * N];
        for i in 0..LAYERS as u16 {
            grid[0].push(Faces {
                lo: i * 2,
                hi: i * 2 + 1,
                top: block::STONE,
                bottom: block::GLOWSTONE,
            });
        }
        let mut mesh = merge(grid);
        let data = encode(&mesh)?;
        assert_eq!(decode(&data, 512)?, mesh);
        for i in 0..data.len() {
            assert!(decode(&data[..i], 512).is_err());
        }
        assert!(decode(&data, 1).is_err());
        mesh.push(mesh[0]);
        assert!(decode(&encode(&mesh)?, 512).is_err());
        mesh.truncate(1);
        mesh[0].end_x = 17;
        assert!(decode(&encode(&mesh)?, 512).is_err());
        Ok(())
    }
}
