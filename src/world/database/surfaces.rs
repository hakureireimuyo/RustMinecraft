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
        PRIMARY KEY(cx,cz,depth)) STRICT, WITHOUT ROWID;",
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
