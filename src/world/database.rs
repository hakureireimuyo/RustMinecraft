//! P1 world header backend. No game or CLI entry point writes this format yet.
use super::state::WorldState;
use definition::Definition;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
mod definition;
mod tests;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const APP: i64 = 0x4d435744;
const SCHEMA: i64 = 1;

#[derive(Debug, Clone, PartialEq)]
struct Header {
    id: [u8; 16],
    revision: i64,
    definition: Definition,
    progress: WorldState,
}
struct Session {
    db: Connection,
    header: Header,
    path: PathBuf,
    _lock: File,
}

fn at<T>(path: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    f().map_err(|e| format!("{}: {e}", path.display()).into())
}

fn read(db: &Connection) -> Result<Header> {
    let pragma = |key| db.pragma_query_value(None, key, |r| r.get::<_, i64>(0));
    if pragma("application_id")? != APP || pragma("user_version")? != SCHEMA {
        return Err("无法识别世界库或版本".into());
    }
    let mut stmt = db.prepare("SELECT slot,world_id,revision,definition,progress FROM world")?;
    let mut rows = stmt.query([])?;
    let row = rows.next()?.ok_or("世界头缺失")?;
    let id = row.get_ref(1)?.as_blob()?.try_into()?;
    let revision = row.get::<_, i64>(2)?;
    if row.get::<_, i64>(0)? != 1 || revision < 0 {
        return Err("非法世界头".into());
    }
    let definition = Definition::decode(row.get_ref(3)?.as_blob()?)?;
    let progress = WorldState::from_bytes(row.get_ref(4)?.as_blob()?)
        .map_err(|_| "世界进度损坏或版本不兼容")?;
    if rows.next()?.is_some() {
        return Err("世界头重复".into());
    }
    Ok(Header {
        id,
        revision,
        definition,
        progress,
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
                let mut id = [0u8; 16];
                getrandom::fill(&mut id)?;
                let data = definition.encode()?;
                publish(path, |temp| {
                    let mut conn = Connection::open(temp)?;
                    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
                    let tx = conn.transaction()?;
                    tx.pragma_update(None, "application_id", APP)?;
                    tx.pragma_update(None, "user_version", SCHEMA)?;
                    tx.execute_batch(
                        "CREATE TABLE world(
                        slot INTEGER PRIMARY KEY CHECK(slot=1),
                        world_id BLOB NOT NULL CHECK(length(world_id)=16),
                        revision INTEGER NOT NULL CHECK(revision>=0),
                        definition BLOB NOT NULL, progress BLOB NOT NULL
                    ) STRICT;",
                    )?;
                    tx.execute(
                        "INSERT INTO world VALUES(1,?,0,?,?)",
                        params![id, data, WorldState::default().to_bytes()?],
                    )?;
                    tx.commit()?;
                    drop(conn);
                    inspect(temp)?;
                    Ok(())
                })?;
            }
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            let header = read(&db)?;
            db.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
            Ok(Self {
                db,
                header,
                path: path.into(),
                _lock: lock,
            })
        })
    }
    fn save(&mut self, progress: WorldState) -> Result<()> {
        self.commit(progress, self.header.revision)
    }
    fn commit(&mut self, progress: WorldState, minimum: i64) -> Result<()> {
        at(&self.path, || {
            let h = &mut self.header;
            let revision = h
                .revision
                .max(minimum)
                .checked_add(1)
                .ok_or("世界修订号已耗尽")?;
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let n = tx.execute(
                "UPDATE world SET progress=?,revision=? WHERE slot=1 AND world_id=? AND revision=?",
                params![progress.to_bytes()?, revision, h.id, h.revision],
            )?;
            if n != 1 {
                return Err("世界身份或修订号已变化，请重新加载".into());
            }
            tx.commit()?;
            h.revision = revision;
            h.progress = progress;
            Ok(())
        })
    }
    fn backup(&self, path: &Path) -> Result<()> {
        at(path, || {
            publish(path, |temp| {
                self.db.backup(rusqlite::DatabaseName::Main, temp, None)?;
                if inspect(temp)? != self.header {
                    return Err("备份与当前世界不一致".into());
                }
                Ok(())
            })
        })
    }
    fn restore(&mut self, source: &Path, before: &Path) -> Result<()> {
        let snapshot = inspect(source)?;
        if snapshot.id != self.header.id || snapshot.definition != self.header.definition {
            return Err(format!("{}: 备份属于不同世界或定义", source.display()).into());
        }
        self.backup(before)?;
        // Schema 1 has no mutable data outside progress. Never roll the revision back.
        self.commit(snapshot.progress, snapshot.revision)?;
        if inspect(&self.path)? != self.header {
            return Err(format!("{}: 恢复后校验失败", self.path.display()).into());
        }
        Ok(())
    }
}
