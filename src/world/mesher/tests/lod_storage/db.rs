use super::*;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Copy, Debug)]
pub(super) struct Key(pub u8, pub i32, pub i32);

pub(super) fn create(db: &Connection, compact: bool, page: u32) {
    let suffix = if compact { " WITHOUT ROWID" } else { "" };
    db.execute_batch(&format!(
        "PRAGMA page_size={page};
        CREATE TABLE lod(level INTEGER NOT NULL,x INTEGER NOT NULL,z INTEGER NOT NULL,
        revision INTEGER NOT NULL, raw_size INTEGER NOT NULL, payload BLOB NOT NULL,
        PRIMARY KEY(level,x,z)){suffix};"
    ))
    .unwrap();
}

pub(super) fn put(db: &Connection, Key(l, x, z): Key, rev: i64, size: usize, data: &[u8]) -> usize {
    db.execute(
        "INSERT INTO lod VALUES (?1,?2,?3,?4,?5,?6)
        ON CONFLICT(level,x,z) DO UPDATE SET revision=excluded.revision,
        raw_size=excluded.raw_size,payload=excluded.payload WHERE lod.revision<=excluded.revision",
        params![l, x, z, rev, size, data],
    )
    .unwrap()
}

pub(super) fn get(db: &Connection, Key(l, x, z): Key, rev: i64) -> Result<Option<Mesh>, String> {
    if !(2..=13).contains(&l) {
        return Err("invalid level".into());
    }
    db.query_row(
        "SELECT raw_size,payload FROM lod WHERE level=?1 AND x=?2 AND z=?3 AND revision=?4",
        params![l, x, z, rev],
        |r| {
            let blob = r
                .get_ref(1)?
                .as_blob()
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(if blob.len() > MAX_BYTES {
                Err("compressed mesh too large".into())
            } else {
                unpack(blob, r.get(0)?, 16 << (l - 2))
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())?
    .transpose()
}
