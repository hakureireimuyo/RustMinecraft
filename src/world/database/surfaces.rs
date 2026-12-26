//! Disposable render pages. Only a requested level and its missing inputs are built.
use super::{Result, runtime::Storage};
use crate::world::{
    ChunkPos, ColumnStep, SolidSpan, SurfaceChunk,
    binary::{Reader, Writer},
    block,
    coords::GENERATION_PAGE_X as SIDE,
    surface::Surface,
    terrain::tile::TileKey,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub(super) fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA synchronous=OFF; CREATE TABLE IF NOT EXISTS surface_pages(
        cx INTEGER, cz INTEGER, step INTEGER, world BLOB NOT NULL, epoch INTEGER NOT NULL,
        revision INTEGER NOT NULL, checksum INTEGER NOT NULL, payload BLOB NOT NULL,
        PRIMARY KEY(cx,cz,step)) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS lod_patches(
        cx INTEGER, cz INTEGER, depth INTEGER, world BLOB NOT NULL, epoch INTEGER NOT NULL,
        revision INTEGER NOT NULL, checksum INTEGER NOT NULL, payload BLOB NOT NULL,
        PRIMARY KEY(cx,cz,depth)) STRICT, WITHOUT ROWID;",
    )?;
    Ok(db)
}

fn encode(page: &SurfaceChunk) -> Result<Vec<u8>> {
    let mut w = Writer::new(512);
    w.bytes(b"MSFP");
    w.u16(1);
    w.u8(page.step() as u8);
    for (_, _, _, column) in page.sampled_columns() {
        w.u16(column.len().try_into()?);
        for span in column {
            w.u16(span.start);
            w.u16(span.end);
            let name = block::info(span.base).name.as_bytes();
            w.u8(name.len().try_into()?);
            w.bytes(name);
            w.u8(span.surface as u8);
        }
    }
    Ok(w.finish())
}
fn decode(bytes: &[u8], step: ColumnStep, height: usize) -> Result<SurfaceChunk> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"MSFP" || r.u16()? != 1 || r.u8()? != step as u8 {
        return Err("无效地表页".into());
    }
    let mut page = SurfaceChunk::at_step(step);
    let mut column = Vec::new();
    for _ in 0..(SIDE / step as usize).pow(2) {
        column.clear();
        let mut last = 0;
        for _ in 0..r.u16()? {
            let start = r.u16()?;
            let end = r.u16()?;
            if start < last || start >= end || end as usize > height {
                return Err("地表范围非法".into());
            }
            last = end;
            let n = r.u8()? as usize;
            let base = block::id_named(std::str::from_utf8(r.take(n)?)?).ok_or("未知方块")?;
            let surface = Surface::from_u8(r.u8()?).ok_or("未知覆盖材质")?;
            column.push(SolidSpan {
                start,
                end,
                base,
                surface,
            });
        }
        page.push_column(&column);
    }
    r.finish()?;
    Ok(page)
}

impl Storage {
    // Only visit chunk rows touched by a vertex or a refinement probe, including shared edges.
    pub(super) fn samples(&self, key: TileKey) -> Result<Vec<ChunkPos>> {
        let [x, z] = key.origin();
        let first = ChunkPos::from_block(x, z);
        let last = ChunkPos::from_block(x + key.width_blocks(), z + key.width_blocks());
        let stride = (key.sample_step() / 2 / SIDE as i32).max(1);
        let mut stmt = self.session.db.prepare_cached(
            "SELECT cz FROM chunks WHERE cx=? AND cz BETWEEN ? AND ? AND (cz-?)%?=0",
        )?;
        let mut positions = Vec::new();
        for cx in (first.x..=last.x).step_by(stride as usize) {
            let mut rows = stmt.query(params![cx, first.z, last.z, first.z, stride])?;
            while let Some(row) = rows.next()? {
                positions.push(ChunkPos::new(cx, row.get(0)?));
            }
        }
        Ok(positions)
    }
    pub(super) fn surface(&self, p: ChunkPos, step: ColumnStep) -> Result<Option<SurfaceChunk>> {
        let (_, Some(revision)) = self.session.source_revision(p, 0)? else {
            return Ok(None);
        };
        Ok(Some(self.derive(p, step, revision)?))
    }
    fn derive(&self, p: ChunkPos, step: ColumnStep, revision: i64) -> Result<SurfaceChunk> {
        let h = &self.session.header;
        let checksum = |data: &[u8]| {
            let mut crc = flate2::Crc::new();
            crc.update(&h.id);
            crc.update(&h.epoch.to_le_bytes());
            crc.update(&revision.to_le_bytes());
            crc.update(&p.x.to_le_bytes());
            crc.update(&p.z.to_le_bytes());
            crc.update(data);
            crc.sum()
        };
        let query = "SELECT payload,checksum FROM surface_pages
            WHERE cx=? AND cz=? AND step=? AND world=? AND epoch=? AND revision=?
            AND length(payload)<=16777216";
        if let Some(cache) = &self.cache
            && let Ok(Some((bytes, crc))) = cache
                .query_row(
                    query,
                    params![p.x, p.z, step as u8, h.id, h.epoch, revision],
                    |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, u32>(1)?)),
                )
                .optional()
            && checksum(&bytes) == crc
            && let Ok(page) = decode(&bytes, step, h.definition.layers() * SIDE)
        {
            return Ok(page);
        }
        let page = if step == ColumnStep::Exact {
            self.session
                .load(p)?
                .ok_or("地表来源缺失")?
                .into_chunk(None)?
                .surface()
                .clone()
        } else {
            let child = self.derive(p, ColumnStep::from_step(step as u8 / 2).unwrap(), revision)?;
            let mut page = SurfaceChunk::at_step(step);
            for z in (0..SIDE).step_by(step as usize) {
                for x in (0..SIDE).step_by(step as usize) {
                    page.push_column(child.column(x, z));
                }
            }
            page
        };
        if let Some(cache) = &self.cache
            && let Ok(data) = encode(&page)
            && let Err(error) = cache.execute(
                "INSERT OR REPLACE INTO surface_pages VALUES(?,?,?,?,?,?,?,?)",
                params![
                    p.x,
                    p.z,
                    step as u8,
                    h.id,
                    h.epoch,
                    revision,
                    checksum(&data),
                    data
                ],
            )
        {
            log::warn!("地表缓存写入失败: {error}");
        }
        Ok(page)
    }
}
