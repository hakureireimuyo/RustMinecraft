//! Named worlds own one locked session. Derived surfaces live in a separate database.
use super::state::WorldState;
use definition::Definition;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
#[cfg(test)]
mod active;
pub(crate) mod maintenance;
mod runtime;
mod surfaces;
pub(super) use runtime::{CommitHandle, Patch, ReaderHandle, Runtime, TileBuild, TileInput};
mod chunks;
mod containers;
pub(super) use containers::Changes;
mod section;
mod voxels;
use voxels::Voxels;
mod definition;
#[cfg(test)]
mod tests;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const APP: i64 = 0x4d435744;
const SCHEMA: i64 = 4;

#[derive(Debug, Clone, PartialEq)]
struct Header {
    id: [u8; 16],
    revision: i64,
    epoch: i64,
    definition: Definition,
    progress: WorldState,
    bag: mc_simulation::Bag,
}
struct Session {
    db: Connection,
    header: Header,
    path: PathBuf,
    _lock: Option<File>,
}

fn at<T>(path: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    f().map_err(|e| format!("{}: {e}", path.display()).into())
}

fn read(db: &Connection) -> Result<Header> {
    let pragma = |key| db.pragma_query_value(None, key, |r| r.get::<_, i64>(0));
    if pragma("application_id")? != APP || pragma("user_version")? != SCHEMA {
        return Err("无法识别世界库或版本，请保留原文件并使用新名称创建世界".into());
    }
    db.prepare("SELECT cx,cz,generation,revision,mask FROM chunks LIMIT 0")?;
    db.prepare("SELECT cx,cz,sy,payload,checksum FROM sections LIMIT 0")?;
    db.prepare("SELECT depth,x,z,revision FROM spatial_revisions LIMIT 0")?;
    db.prepare("SELECT cx,cz,x,y,z,payload FROM block_entities LIMIT 0")?;
    let mut stmt =
        db.prepare("SELECT slot,world_id,revision,definition,progress,epoch,bag FROM world")?;
    let mut rows = stmt.query([])?;
    let row = rows.next()?.ok_or("世界头缺失")?;
    let id = row.get_ref(1)?.as_blob()?.try_into()?;
    let revision = row.get::<_, i64>(2)?;
    let epoch = row.get::<_, i64>(5)?;
    if row.get::<_, i64>(0)? != 1 || !(0..=revision).contains(&epoch) {
        return Err("非法世界头".into());
    }
    let definition = Definition::decode(row.get_ref(3)?.as_blob()?)?;
    let progress = WorldState::from_bytes(row.get_ref(4)?.as_blob()?)
        .map_err(|_| "世界进度损坏或版本不兼容")?;
    let bag = containers::decode_bag(row.get_ref(6)?.as_blob()?)?;
    if rows.next()?.is_some() {
        return Err("世界头重复".into());
    }
    Ok(Header {
        id,
        revision,
        epoch,
        definition,
        progress,
        bag,
    })
}
fn inspect(path: &Path) -> Result<Header> {
    at(path, || {
        read(&Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?)
    })
}

// Publish a closed, validated database without replacing an existing destination.
fn publish(path: &Path, build: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let temp = path.with_extension(format!("{:016x}.tmp", getrandom::u64()?));
    File::create_new(&temp)?;
    let result = build(&temp).and_then(|_| {
        fs::hard_link(&temp, path)?;
        Ok(())
    });
    let _ = fs::remove_file(temp);
    result
}

impl Session {
    fn initialize(conn: &mut Connection, definition: &Definition) -> Result<()> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id)?;
        let data = definition.encode()?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;",
        )?;
        let tx = conn.transaction()?;
        tx.pragma_update(None, "application_id", APP)?;
        tx.pragma_update(None, "user_version", SCHEMA)?;
        tx.execute_batch(
            "CREATE TABLE world(
            slot INTEGER PRIMARY KEY CHECK(slot=1),
            world_id BLOB NOT NULL CHECK(length(world_id)=16),
            revision INTEGER NOT NULL CHECK(revision>=0),
            definition BLOB NOT NULL, progress BLOB NOT NULL, epoch INTEGER NOT NULL CHECK(epoch>=0),
            bag BLOB NOT NULL
        ) STRICT;",
        )?;
        tx.execute_batch(chunks::TABLES)?;
        tx.execute_batch(containers::TABLE)?;
        tx.execute(
            "INSERT INTO world VALUES(1,?,0,?,?,0,?)",
            params![
                id,
                data,
                WorldState::default().to_bytes()?,
                containers::encode_bag(Default::default())
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn temporary(definition: &Definition) -> Result<Self> {
        // An empty SQLite filename creates a private database deleted on close.
        let mut db = Connection::open("")?;
        Self::initialize(&mut db, definition)?;
        Ok(Self {
            header: read(&db)?,
            db,
            path: "<temporary>".into(),
            _lock: None,
        })
    }

    fn open(path: &Path, create: Option<Definition>) -> Result<Self> {
        at(path, || {
            let lock = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(path.with_extension("lock"))?;
            lock.try_lock()
                .map_err(|e| format!("无法取得世界写锁: {e}"))?;
            if let Some(definition) = create {
                publish(path, |temp| {
                    let mut conn = Connection::open(temp)?;
                    Self::initialize(&mut conn, &definition)?;
                    drop(conn);
                    inspect(temp)?;
                    Ok(())
                })?;
            }
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            let header = read(&db)?;
            db.execute_batch(
                "PRAGMA foreign_keys=ON; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;",
            )?;
            Ok(Self {
                db,
                header,
                path: path.into(),
                _lock: Some(lock),
            })
        })
    }
    fn load(&self, p: super::coords::ChunkPos) -> Result<Option<Voxels>> {
        at(&self.path, || {
            chunks::load(&self.db, &self.header, p).map_err(|e| format!("区块 {p:?}: {e}").into())
        })
    }
    #[cfg(test)]
    fn save(&mut self, progress: WorldState) -> Result<()> {
        self.save_chunks(progress, &mut [])
    }
    fn save_chunks(&mut self, progress: WorldState, batch: &mut [Voxels]) -> Result<()> {
        self.save_batch(progress, batch, self.header.bag, &Changes::new())
    }
    fn save_batch(
        &mut self,
        progress: WorldState,
        batch: &mut [Voxels],
        bag: mc_simulation::Bag,
        entities: &Changes,
    ) -> Result<()> {
        let mut changed = vec![];
        self.commit(progress, bag, None, |tx, h, revision| {
            let mut parents = chunks::Parents::new();
            let mut positions = std::collections::HashSet::new();
            for c in batch.iter() {
                if !positions.insert(c.pos) {
                    return Err("同一批次含重复区块".into());
                }
                changed.push(chunks::write(tx, h, c, revision, &mut parents)?);
            }
            for (&cell, &(old, next)) in entities {
                containers::write(tx, cell, old, next)?;
            }
            chunks::flush(tx, parents, revision)
        })?;
        for (c, updated) in batch.iter_mut().zip(changed) {
            if updated {
                c.revision = Some(self.header.revision);
            }
            for sy in std::mem::take(&mut c.dirty) {
                if let Some(super::chunk::CubeBlocks::Dense(data)) = c.cubes.get(&sy) {
                    let first = data[0];
                    if data.iter().all(|&v| v == first) {
                        c.cubes.insert(sy, super::chunk::CubeBlocks::Uniform(first));
                    }
                }
                if c.cubes[&sy].is_air() {
                    c.cubes.remove(&sy);
                }
            }
        }
        Ok(())
    }
    fn commit(
        &mut self,
        progress: WorldState,
        bag: mc_simulation::Bag,
        restore: Option<i64>,
        apply: impl FnOnce(&Connection, &Header, i64) -> Result<()>,
    ) -> Result<()> {
        at(&self.path, || {
            let h = &mut self.header;
            let revision = h
                .revision
                .max(restore.unwrap_or(0))
                .checked_add(1)
                .ok_or("世界修订号已耗尽")?;
            let epoch = if restore.is_some() { revision } else { h.epoch };
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let n = tx.execute(
                "UPDATE world SET progress=?,revision=?,epoch=?
                 WHERE slot=1 AND world_id=? AND revision=?",
                params![progress.to_bytes()?, revision, epoch, h.id, h.revision],
            )?;
            if n != 1 {
                return Err("世界身份或修订号已变化，请重新加载".into());
            }
            if bag != h.bag
                && tx.execute(
                    "UPDATE world SET bag=? WHERE slot=1 AND bag=?",
                    params![containers::encode_bag(bag), containers::encode_bag(h.bag)],
                )? != 1
            {
                return Err("玩家背包与存档不一致，操作已取消".into());
            }
            apply(&tx, h, revision)?;
            tx.commit()?;
            h.revision = revision;
            h.epoch = epoch;
            h.progress = progress;
            h.bag = bag;
            Ok(())
        })
    }
    fn backup(&self, path: &Path) -> Result<()> {
        at(path, || {
            publish(path, |temp| {
                self.db.backup(rusqlite::DatabaseName::Main, temp, None)?;
                let copy = Connection::open_with_flags(temp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                if read(&copy)? != self.header {
                    return Err("备份与当前世界不一致".into());
                }
                chunks::verify(&copy, &self.header)?;
                Ok(())
            })
        })
    }
    fn restore(&mut self, source: &Path, before: &Path) -> Result<()> {
        let mut reader = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let snapshot_tx = reader.transaction()?;
        let snapshot = at(source, || read(&snapshot_tx))?;
        if snapshot.id != self.header.id || snapshot.definition != self.header.definition {
            return Err(format!("{}: 备份属于不同世界或定义", source.display()).into());
        }
        self.backup(before)?;
        self.commit(
            snapshot.progress,
            snapshot.bag,
            Some(snapshot.revision),
            |tx, h, revision| {
                at(source, || {
                    chunks::restore(&snapshot_tx, &snapshot, tx, h, revision)
                })
            },
        )?;
        if inspect(&self.path)? != self.header {
            return Err(format!("{}: 恢复后校验失败", self.path.display()).into());
        }
        Ok(())
    }
}
