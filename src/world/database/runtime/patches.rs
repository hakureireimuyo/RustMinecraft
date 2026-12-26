//! Horizontal faces in node-local sample units. Walls depend on the visible neighbours.
use super::{
    ChunkPos, HashMap, HashSet, ReaderHandle, Result, Storage, SurfaceChunk, TileKey, World, block,
};
use crate::world::{
    binary::{Reader, Writer},
    block::BlockId,
    surface::{SolidSpan, Surface},
};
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
fn extract(surface: &SurfaceChunk) -> Vec<Patch> {
    let mut grid: Grid = vec![vec![]; N * N];
    for (i, column) in grid.iter_mut().enumerate() {
        for s in surface.column(i % N, i / N) {
            let top = s.material(s.end - 1);
            if let Some(last) = column.last_mut()
                && last.hi == s.start
            {
                last.hi = s.end;
                last.top = top;
            } else {
                column.push(Faces {
                    lo: s.start,
                    hi: s.end,
                    top,
                    bottom: s.material(s.start),
                });
            }
        }
        // Keep the visible roof even when a column contains many caves.
        if column.len() > LAYERS {
            column.drain(..column.len() - LAYERS);
        }
    }
    merge(grid)
}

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
    const LIMIT: usize = 8 + N * N * LAYERS * (8 + 2 * 256);
    db.query_row(
        "SELECT payload,checksum FROM lod_patches WHERE cx=? AND cz=? AND depth=?
         AND world=? AND epoch=? AND revision=? AND length(payload)<=?",
        params![k.p.x, k.p.z, k.depth, s.world, s.epoch, s.revision, LIMIT],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

impl ReaderHandle {
    fn access<T>(&self, f: impl FnOnce(&Storage) -> Result<T>) -> Result<T> {
        let owner = self.storage.upgrade().ok_or("世界会话已关闭")?;
        let db = owner.lock().map_err(|_| "世界会话锁损坏")?;
        f(&db)
    }
    fn resolve(&self, k: Node) -> Result<Vec<Patch>> {
        let snapshot = self.access(|db| {
            let Some(s) = db.source(k)? else {
                return Ok(None);
            };
            let cached = db.cache.as_ref().and_then(|c| read_cache(c, k, s));
            Ok(Some((s, db.session.header.definition.layers() * N, cached)))
        })?;
        let Some((s, height, cached)) = snapshot else {
            return Ok(vec![]);
        };
        if let Some((bytes, crc)) = cached
            && crc == checksum(k, s, &bytes)
            && let Ok(mesh) = decode(&bytes, height)
        {
            return Ok(mesh);
        }
        let mesh = if k.depth == 0 {
            let voxels = self
                .access(|db| db.session.load(k.p))?
                .ok_or("表面来源缺失")?;
            extract(voxels.into_chunk(None)?.surface())
        } else {
            let mut grid = vec![vec![]; N * N];
            let depth = k.depth - 1;
            for dz in 0..2 {
                for dx in 0..2 {
                    let p = ChunkPos::new(
                        k.p.x + ((dx as i32) << depth),
                        k.p.z + ((dz as i32) << depth),
                    );
                    reduce(&mut grid, &self.resolve(Node { p, depth })?, dx, dz);
                }
            }
            merge(grid)
        };
        let bytes = encode(&mesh)?;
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
        })?;
        Ok(mesh)
    }
    pub(in crate::world) fn tile(&self, key: TileKey) -> Result<TileInput> {
        let positions = self.access(|db| db.samples(key))?;
        let mut input = TileInput::default();
        if positions.is_empty() {
            return Ok(input);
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
                for d in 0..=depth {
                    active.insert(Node::at(p, d));
                }
            }
        }
        let live: HashMap<_, _> = positions
            .iter()
            .filter_map(|p| region.live.get(p).map(|s| (*p, s.clone())))
            .collect();
        drop(region);
        let mut visited = HashSet::new();
        for p in positions {
            input.known.insert(p);
            if let Some(surface) = live.get(&p) {
                input.project(key, Node::at(p, 0), extract(surface));
                continue;
            }
            // The chunk can still be in flight when the parent tile is requested.
            if active.contains(&Node::at(p, 0)) {
                let v = self
                    .access(|db| db.session.load(p))?
                    .ok_or("活动区体素缺失")?;
                input.project(key, Node::at(p, 0), extract(v.into_chunk(None)?.surface()));
                continue;
            }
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
                input.project(key, k, self.resolve(k)?);
            }
        }
        Ok(input)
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
