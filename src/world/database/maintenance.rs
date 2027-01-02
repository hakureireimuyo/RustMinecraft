//! Offline operations on a named world. No caller-supplied filesystem paths.
use super::{Header, Result, Session, fs, inspect};
use crate::world::spec::WorldSpec;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub(crate) enum Action {
    Storage,
    Backup,
    Restore(String),
    ClearCache,
}

const CACHE_FILES: [&str; 4] = [
    "cache.sqlite",
    "cache.sqlite-journal",
    "cache.sqlite-wal",
    "cache.sqlite-shm",
];

fn checked(path: &Path, directory: bool) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(m) if (directory && m.is_dir()) || (!directory && m.is_file()) => Ok(Some(m.len())),
        Ok(_) => Err(format!("路径类型不符或为符号链接，拒绝操作 {}", path.display()).into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display()).into()),
    }
}

fn snapshot_dir(root: &Path, header: &Header) -> Result<PathBuf> {
    checked(root, true)?;
    let id = u128::from_be_bytes(header.id);
    let dir = root.join(format!("{id:032x}"));
    checked(&dir, true)?;
    Ok(dir)
}

pub(crate) fn valid_snapshot(id: &str) -> bool {
    id.split_once('-').is_some_and(|(rev, nonce)| {
        rev.bytes().all(|b| b.is_ascii_digit())
            && rev.parse::<i64>().is_ok()
            && nonce.len() == 16
            && nonce.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

pub(crate) fn run(name: &str, action: Action) -> Result<String> {
    let dir = WorldSpec::dir(name)?;
    let worlds_root = crate::paths::worlds_dir();
    let backups_root = crate::paths::backups_dir();
    checked(&worlds_root, true)?;
    manage(&dir, &backups_root, action)
}

fn manage(dir: &Path, root: &Path, action: Action) -> Result<String> {
    checked(dir, true)?;
    let path = dir.join("world.sqlite");
    let size = checked(&path, false)?.ok_or("找不到世界库，请先进入一次命名世界并保存退出")?;
    for name in [
        "world.lock",
        "world.sqlite-journal",
        "world.sqlite-wal",
        "world.sqlite-shm",
    ] {
        checked(&dir.join(name), false)?;
    }
    if action == Action::Storage {
        let h = inspect(&path)?;
        let snapshots = snapshot_dir(root, &h)?;
        let mut lines = Vec::new();
        let mut total = 0;
        if snapshots.try_exists()? {
            for file in fs::read_dir(&snapshots)? {
                let file = file?.path();
                if file.extension().is_some_and(|e| e == "sqlite")
                    && let Some(id) = file
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| valid_snapshot(s))
                {
                    let bytes = checked(&file, false)?.ok_or("备份已被移除")?;
                    total += bytes;
                    lines.push(format!("{id}  {bytes} B"));
                }
            }
        }
        lines.sort();
        let cache: u64 = cache_files(dir)?.iter().map(|(_, n)| n).sum();
        return Ok(format!(
            "修订号 {}，游戏时间 {:.1} 秒\n世界库 {size} B，缓存库及日志 {cache} B，备份 {total} B\n{}",
            h.revision,
            h.progress.elapsed_seconds,
            lines.join("\n")
        ));
    }
    let mut session = Session::open(&path, None)?;
    if action == Action::ClearCache {
        let mut freed = 0;
        for (file, bytes) in cache_files(dir)? {
            fs::remove_file(&file)?;
            freed += bytes;
        }
        return Ok(format!("已清理 {freed} B 缓存，后续按需重建"));
    }
    let snapshots = snapshot_dir(root, &session.header)?;
    let id = format!("{}-{:016x}", session.header.revision, getrandom::u64()?);
    let target = snapshots.join(format!("{id}.sqlite"));
    match action {
        Action::Backup => {
            fs::create_dir_all(&snapshots)?;
            session.backup(&target)?;
            Ok(format!("已备份并校验 {}\n快照编号 {id}", target.display()))
        }
        Action::Restore(source) => {
            if !valid_snapshot(&source) {
                return Err("快照编号无效".into());
            }
            let file = snapshots.join(format!("{source}.sqlite"));
            checked(&file, false)?.ok_or("未找到该世界的快照，请用 storage 查看编号")?;
            session.restore(&file, &target)?;
            Ok(format!(
                "已恢复至修订号 {}，恢复前快照编号 {id}",
                session.header.revision
            ))
        }
        _ => unreachable!(),
    }
}

fn cache_files(dir: &Path) -> Result<Vec<(PathBuf, u64)>> {
    let mut files = vec![];
    for name in CACHE_FILES {
        let path = dir.join(name);
        if let Some(bytes) = checked(&path, false)? {
            files.push((path, bytes));
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{
        ChunkPos, block,
        database::{
            Voxels,
            tests::{Temp, state, terrain},
        },
    };

    #[test]
    fn snapshots_preserve_before_image_and_cache_clear_is_scoped() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        let root = dir.join("backups");
        let path = dir.join("world.sqlite");
        let run = |action| manage(dir, &root, action);
        assert!(run(Action::Storage).is_err());
        assert!(!root.exists() && !path.exists());
        let mut db = Session::open(&path, Some(terrain()))?;
        let pos = ChunkPos::new(0, 0);
        let mut chunk = Voxels::empty(&db.header, pos)?;
        chunk.set([0, 10, 0], block::STONE)?;
        db.save_chunks(state(10.), &mut [chunk])?;
        let snapshots = snapshot_dir(&root, &db.header)?;
        for name in CACHE_FILES {
            fs::write(dir.join(name), b"cache")?;
        }
        fs::write(dir.join("keep.sqlite"), b"keep")?;
        assert!(run(Action::Storage)?.contains("20 B"));
        assert!(run(Action::ClearCache).is_err());
        assert!(run(Action::Backup).is_err());
        drop(db);
        run(Action::Backup)?;
        let file = fs::read_dir(&snapshots)?.next().unwrap()?.path();
        let id = file.file_stem().unwrap().to_str().unwrap().to_owned();
        assert!(run(Action::Storage)?.contains(&id));
        let mut db = Session::open(&path, None)?;
        let mut chunk = db.load(pos)?.unwrap();
        chunk.set([0, 10, 0], block::SNOW)?;
        db.save_chunks(state(20.), &mut [chunk])?;
        assert!(run(Action::Restore(id.clone())).is_err());
        drop(db);
        run(Action::Restore(id))?;
        run(Action::ClearCache)?;
        for name in CACHE_FILES {
            assert!(!dir.join(name).exists());
        }
        assert_eq!(fs::read(dir.join("keep.sqlite"))?, b"keep");
        let db = Session::open(&path, None)?;
        assert_eq!(db.header.progress, state(10.));
        assert_eq!(db.header.revision, 3);
        assert_eq!(db.load(pos)?.unwrap().get([0, 10, 0])?, block::STONE);
        let before = fs::read_dir(&snapshots)?
            .map(|f| f.unwrap().path())
            .find(|p| p != &file)
            .unwrap();
        let saved = Session::open(&before, None)?;
        assert_eq!(saved.header.progress, state(20.));
        assert_eq!(saved.load(pos)?.unwrap().get([0, 10, 0])?, block::SNOW);
        Ok(())
    }

    #[test]
    fn corrupt_sections_cannot_be_published_as_good_backups() -> Result<()> {
        let temp = Temp::new();
        let mut db = Session::open(&temp.0.join("world.sqlite"), Some(terrain()))?;
        let mut chunk = Voxels::empty(&db.header, ChunkPos::new(0, 0))?;
        chunk.set([0, 0, 0], block::STONE)?;
        db.save_chunks(state(1.), &mut [chunk])?;
        db.db.execute("UPDATE sections SET payload=x'00'", [])?;
        let path = temp.0.join("backup.sqlite");
        assert!(db.backup(&path).is_err());
        assert!(!path.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linked_cache_sidecar_blocks_cleanup_before_deletion() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        let path = dir.join("world.sqlite");
        drop(Session::open(&path, Some(terrain()))?);
        fs::write(dir.join("cache.sqlite"), b"keep")?;
        std::os::unix::fs::symlink(&path, dir.join("cache.sqlite-wal"))?;
        assert!(manage(dir, &dir.join("backups"), Action::ClearCache).is_err());
        assert_eq!(fs::read(dir.join("cache.sqlite"))?, b"keep");
        assert_eq!(inspect(&path)?.revision, 0);
        Ok(())
    }
}
