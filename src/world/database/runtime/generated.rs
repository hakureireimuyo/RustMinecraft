use super::{ReaderHandle, TileKey};
use crate::world::terrain::tile::TileSummary;
use rusqlite::params;

fn checksum(world: &[u8; 16], key: TileKey, bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(world);
    crc.update(&crate::world::store::GENERATION_SEMANTICS_VERSION.to_le_bytes());
    crc.update(&[key.level]);
    crc.update(&key.x.to_le_bytes());
    crc.update(&key.z.to_le_bytes());
    crc.update(bytes);
    crc.sum()
}

impl ReaderHandle {
    pub(in crate::world) fn generated_tile(
        &self,
        key: TileKey,
        height: usize,
    ) -> Option<TileSummary> {
        let (world, hash, bytes) = self
            .access(|db| {
                let cache = db.cache.as_ref().ok_or("缓存未打开")?;
                let mut stmt = cache.prepare_cached(
                    "SELECT checksum,payload FROM generated_tiles
                 WHERE x=? AND z=? AND level=? AND length(payload)<=16384",
                )?;
                let (hash, bytes) = stmt.query_row(params![key.x, key.z, key.level], |r| {
                    Ok((r.get::<_, u32>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?;
                Ok((db.session.header.id, hash, bytes))
            })
            .ok()?;
        if checksum(&world, key, &bytes) != hash {
            return None;
        }
        let summary = TileSummary::unpack_generated(key, height, &bytes).ok()?;
        #[cfg(test)]
        self.metrics
            .generated_hits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(summary)
    }

    pub(in crate::world) fn store_generated(&self, summary: &TileSummary) {
        let Ok(bytes) = summary.pack_generated() else {
            return;
        };
        if bytes.len() > 16384 {
            return;
        }
        let key = summary.key;
        // Eviction follows insertion order. Hits never need a write transaction.
        let _ = self.access(|db| {
            if let Some(cache) = &db.cache {
                let hash = checksum(&db.session.header.id, key, &bytes);
                cache
                    .prepare_cached(
                        "INSERT OR REPLACE INTO generated_tiles(x,z,level,checksum,payload)
                     VALUES(?,?,?,?,?)",
                    )?
                    .execute(params![key.x, key.z, key.level, hash, bytes])?;
            }
            Ok(())
        });
    }
}
