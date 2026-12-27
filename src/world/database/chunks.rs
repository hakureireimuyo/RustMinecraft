use super::{Header, Result, section, voxels::Voxels};
use crate::world::{
    coords::{ChunkPos, VOXEL_SECTION_SIZE},
    store::GENERATION_SEMANTICS_VERSION,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;
mod ownership;

pub(super) const TABLES: &str = "
CREATE TABLE chunks(cx INTEGER,cz INTEGER,generation INTEGER NOT NULL,revision INTEGER NOT NULL CHECK(revision>0),mask BLOB NOT NULL,PRIMARY KEY(cx,cz)) STRICT, WITHOUT ROWID;
CREATE TABLE sections(cx INTEGER,cz INTEGER,sy INTEGER,payload BLOB NOT NULL,checksum INTEGER NOT NULL,
 PRIMARY KEY(cx,cz,sy),FOREIGN KEY(cx,cz) REFERENCES chunks(cx,cz) ON DELETE CASCADE) STRICT;
CREATE TABLE spatial_revisions(depth INTEGER,x INTEGER,z INTEGER,revision INTEGER NOT NULL CHECK(revision>0),PRIMARY KEY(depth,x,z)) STRICT, WITHOUT ROWID;";

fn checksum(pos: ChunkPos, sy: usize, data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(&pos.x.to_le_bytes());
    crc.update(&pos.z.to_le_bytes());
    crc.update(&(sy as u32).to_le_bytes());
    crc.update(data);
    crc.sum()
}
fn meta(db: &Connection, h: &Header, p: ChunkPos) -> Result<Option<(i64, u128)>> {
    let row = db
        .query_row(
            "SELECT generation,revision,mask FROM chunks WHERE cx=? AND cz=?",
            params![p.x, p.z],
            |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, [u8; 16]>(2)?,
                ))
            },
        )
        .optional()?;
    if let Some((generation, rev, mask)) = row {
        let mask = u128::from_le_bytes(mask);
        if generation != GENERATION_SEMANTICS_VERSION
            || !(1..=h.revision).contains(&rev)
            || mask.checked_shr(h.definition.layers() as u32).unwrap_or(0) != 0
        {
            return Err("区块版本或段位图非法".into());
        }
        Ok(Some((rev, mask)))
    } else {
        Ok(None)
    }
}

pub(super) fn load(db: &Connection, h: &Header, p: ChunkPos) -> Result<Option<Voxels>> {
    let mut chunk = Voxels::empty(h, p)?;
    let metadata = meta(db, h, p)?;
    let mut mask = metadata.map_or(0, |m| m.1);
    let mut stmt =
        db.prepare_cached("SELECT sy,payload,checksum FROM sections WHERE cx=? AND cz=?")?;
    let mut rows = stmt.query(params![p.x, p.z])?;
    let mut multi = Vec::new();
    while let Some(row) = rows.next()? {
        let sy = row.get::<_, usize>(0)?;
        if sy >= h.definition.layers() || mask & (1 << sy) == 0 {
            return Err("体素段与位图不符".into());
        }
        let data = row.get_ref(1)?.as_blob()?;
        if checksum(p, sy, data) != row.get::<_, u32>(2)? {
            return Err("体素段校验失败".into());
        }
        let (cube, has_objects) = section::decode_with_ownership(data)?;
        if has_objects {
            multi.push(sy);
        }
        chunk.cubes.insert(sy, cube);
        mask ^= 1 << sy;
    }
    if mask != 0 {
        return Err("缺少体素段".into());
    }
    if !multi.is_empty() {
        ownership::verify(db, h, &chunk, &multi)?;
    }
    super::containers::load(db, &mut chunk)?;
    Ok(metadata.map(|(rev, _)| {
        chunk.revision = Some(rev);
        chunk
    }))
}

// Depth counts doublings from one chunk. It is independent of display LOD numbering.
pub(super) type Parents = BTreeSet<(u32, i32, i32)>;
pub(super) fn flush(db: &Connection, parents: Parents, revision: i64) -> Result<()> {
    let mut stmt = db.prepare_cached(
        "INSERT INTO spatial_revisions VALUES(?,?,?,?)
         ON CONFLICT(depth,x,z) DO UPDATE SET revision=excluded.revision
         WHERE revision<>excluded.revision",
    )?;
    for (depth, x, z) in parents {
        stmt.execute(params![depth, x, z, revision])?;
    }
    Ok(())
}

pub(super) fn write(
    db: &Connection,
    h: &Header,
    c: &Voxels,
    revision: i64,
    parents: &mut Parents,
) -> Result<bool> {
    let p = c.pos;
    if c.origin != (h.id, h.epoch) {
        return Err("区块来自其他世界或恢复前的会话".into());
    }
    let old = meta(db, h, p)?;
    if old.map(|m| m.0) != c.revision {
        return Err("区块版本冲突".into());
    }
    let mut mask = old.map_or(0, |m| m.1);
    let mut changed = old.is_none();
    if changed {
        db.execute(
            "INSERT INTO chunks VALUES(?,?,?,?,?)",
            params![
                p.x,
                p.z,
                GENERATION_SEMANTICS_VERSION,
                revision,
                mask.to_le_bytes()
            ],
        )?;
    }
    for &sy in &c.dirty {
        let bytes = section::encode(&c.cubes[&sy])?;
        // A dirty resident section must not silently repair a missing or damaged row.
        if mask & (1 << sy) != 0 {
            let mut stmt = db.prepare_cached(
                "SELECT payload,checksum FROM sections WHERE cx=? AND cz=? AND sy=?",
            )?;
            let mut rows = stmt.query(params![p.x, p.z, sy])?;
            let row = rows.next()?.ok_or("修改前体素段已缺失")?;
            let previous = row.get_ref(0)?.as_blob()?;
            if checksum(p, sy, previous) != row.get::<_, u32>(1)? {
                return Err("修改前体素段校验失败".into());
            }
            if bytes.as_deref() == Some(previous) {
                continue;
            }
        }
        if let Some(data) = bytes {
            let crc = checksum(p, sy, &data);
            if mask & (1 << sy) == 0 {
                db.execute(
                    "INSERT INTO sections VALUES(?,?,?,?,?)",
                    params![p.x, p.z, sy, data, crc],
                )?;
            } else {
                db.execute(
                    "UPDATE sections SET payload=?,checksum=? WHERE cx=? AND cz=? AND sy=?",
                    params![data, crc, p.x, p.z, sy],
                )?;
            }
            changed = true;
            mask |= 1 << sy;
        } else if mask & (1 << sy) != 0 {
            if db.execute(
                "DELETE FROM sections WHERE cx=? AND cz=? AND sy=?",
                params![p.x, p.z, sy],
            )? != 1
            {
                return Err("待删除的段已丢失".into());
            }
            mask &= !(1 << sy);
            changed = true;
        }
    }
    if changed {
        db.execute(
            "UPDATE chunks SET revision=?,mask=? WHERE cx=? AND cz=?",
            params![revision, mask.to_le_bytes(), p.x, p.z],
        )?;
        for depth in 1..=MAX_DEPTH {
            let span = 1 << depth;
            parents.insert((depth, p.x.div_euclid(span), p.z.div_euclid(span)));
        }
    }
    Ok(changed)
}

pub(super) fn verify(db: &Connection, header: &Header) -> Result<()> {
    let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" || db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(format!("备份结构或外键校验失败 ({check})").into());
    }
    let mut stmt = db.prepare("SELECT cx,cz FROM chunks")?;
    let positions = stmt.query_map([], |r| Ok(ChunkPos::new(r.get(0)?, r.get(1)?)))?;
    for pos in positions {
        load(db, header, pos?)?.ok_or("备份区块缺失")?;
    }
    Ok(())
}

// Rebuild derived indices from validated sections, one chunk at a time. The caller
// pins the source snapshot and rolls back all destination changes on any error.
pub(super) fn restore(
    source: &Connection,
    snapshot: &Header,
    db: &Connection,
    h: &Header,
    revision: i64,
) -> Result<()> {
    if source.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("备份包含孤立的体素段或方块实体".into());
    }
    db.execute_batch("DELETE FROM block_entities;DELETE FROM sections;DELETE FROM chunks;DELETE FROM spatial_revisions;")?;
    let mut stmt = source.prepare("SELECT cx,cz FROM chunks")?;
    let positions = stmt.query_map([], |r| Ok(ChunkPos::new(r.get(0)?, r.get(1)?)))?;
    for pos in positions {
        let mut c = load(source, snapshot, pos?)?.ok_or("备份区块缺失")?;
        c.origin = (h.id, h.epoch);
        c.revision = None;
        c.dirty.extend(c.cubes.keys().copied());
        let mut parents = Parents::new();
        write(db, h, &c, revision, &mut parents)?;
        for (&cell, &entity) in &c.entities {
            super::containers::write(db, cell, Default::default(), entity)?;
        }
        flush(db, parents, revision)?;
    }
    Ok(())
}

pub(super) const MAX_DEPTH: u32 = ((crate::lod::TILE_BASE_BLOCKS << crate::lod::TILE_MAX_LEVEL)
    / VOXEL_SECTION_SIZE as i32)
    .ilog2();

impl super::Session {
    // A missing revision means no committed source in this node. The epoch also
    // invalidates algorithm-only nodes if a restore removed their last chunk.
    pub(super) fn source_revision(&self, p: ChunkPos, depth: u32) -> Result<(i64, Option<i64>)> {
        super::at(&self.path, || {
            p.checked_origin().ok_or("非法区块坐标")?;
            if depth > MAX_DEPTH {
                return Err("空间索引深度越界".into());
            }
            let span = 1i32 << depth;
            let revision = if depth == 0 {
                meta(&self.db, &self.header, p)?.map(|m| m.0)
            } else {
                self.db
                    .query_row(
                        "SELECT revision FROM spatial_revisions WHERE depth=? AND x=? AND z=?",
                        params![depth, p.x.div_euclid(span), p.z.div_euclid(span)],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
            };
            if revision.is_some_and(|r| !(1..=self.header.revision).contains(&r)) {
                return Err("空间版本越界".into());
            }
            Ok((self.header.epoch, revision))
        })
    }
}
