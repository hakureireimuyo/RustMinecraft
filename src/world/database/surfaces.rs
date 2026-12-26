//! Disposable LOD nodes and sparse queries for the sampled world area.
use super::{Result, runtime::Storage};
use crate::world::{ChunkPos, coords::GENERATION_PAGE_X as SIDE, terrain::tile::TileKey};
use rusqlite::{Connection, params};
use std::path::Path;

pub(super) fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA synchronous=OFF; CREATE TABLE IF NOT EXISTS lod_patches(
        cx INTEGER, cz INTEGER, depth INTEGER, world BLOB NOT NULL, epoch INTEGER NOT NULL,
        revision INTEGER NOT NULL, checksum INTEGER NOT NULL, payload BLOB NOT NULL,
        PRIMARY KEY(cx,cz,depth)) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS generated_tiles(
        id INTEGER PRIMARY KEY, x INTEGER NOT NULL, z INTEGER NOT NULL, level INTEGER NOT NULL,
        checksum INTEGER NOT NULL, payload BLOB NOT NULL CHECK(length(payload)<=16384),
        UNIQUE(x,z,level)) STRICT;
        CREATE TRIGGER IF NOT EXISTS trim_generated AFTER INSERT ON generated_tiles BEGIN
            DELETE FROM generated_tiles WHERE id <= NEW.id - 8192;
        END;",
    )?;
    Ok(db)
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
}

#[test]
fn generated_tiles_evict_oldest_and_limit_payload() -> Result<()> {
    let db = open(Path::new(":memory:"))?;
    db.execute_batch(
        "WITH RECURSIVE tiles(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM tiles WHERE x<8193)
         INSERT INTO generated_tiles(x,z,level,checksum,payload) SELECT x,0,0,0,x'00' FROM tiles;",
    )?;
    let stats: (i64, i64) =
        db.query_row("SELECT count(*),min(x) FROM generated_tiles", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    assert_eq!(stats, (8192, 2));
    assert!(db.execute("INSERT INTO generated_tiles(x,z,level,checksum,payload) VALUES(1,0,0,0,zeroblob(16385))", []).is_err());
    Ok(())
}
