use super::*;
use crate::world::{Algorithm, terrain::Biome};

pub(super) struct Temp(pub(super) PathBuf);
impl Temp {
    pub(super) fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("mc-world-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
pub(super) fn terrain() -> Definition {
    Definition::Terrain {
        seed: 42,
        algorithm: Algorithm::Natural,
        height: 1024,
        biome: Some(Biome::Steppe),
        persistence: 0.6,
        wobble: true,
    }
}
pub(super) fn state(elapsed_seconds: f32) -> WorldState {
    WorldState { elapsed_seconds }
}

#[test]
fn definitions_are_bounded_and_versioned() -> Result<()> {
    for def in [terrain(), Definition::scene("occlusion-test", 512)?] {
        let data = def.encode()?;
        assert_eq!(Definition::decode(&data)?, def);
        for i in 0..data.len() {
            assert!(Definition::decode(&data[..i]).is_err());
        }
        for i in [0, 4, 6, 10, data.len() - 1] {
            let mut bad = data.clone();
            bad[i] ^= 255;
            assert!(Definition::decode(&bad).is_err());
        }
        assert!(Definition::decode(&[&data[..], &[0]].concat()).is_err());
    }
    let mut bad = terrain();
    if let Definition::Terrain { persistence, .. } = &mut bad {
        *persistence = f32::NAN;
    }
    assert!(bad.encode().is_err());
    Ok(())
}

#[test]
fn exclusive_writer_and_read_only_inspection() -> Result<()> {
    let temp = Temp::new();
    let path = temp.0.join("world.sqlite");
    assert!(inspect(&path).is_err());
    assert!(Session::open(&path, None).is_err());
    assert!(!path.exists());
    let mut s = Session::open(&path, Some(terrain()))?;
    assert_eq!(s.header.progress, state(0.));
    assert_eq!(s.header.revision, 0);
    assert!(Session::open(&path, None).is_err());
    s.save(state(15.25))?;
    let expected = inspect(&path)?;
    assert_eq!(expected, s.header);
    drop(s);
    assert!(Session::open(&path, Some(terrain())).is_err());
    assert_eq!(Session::open(&path, None)?.header, expected);
    Ok(())
}

#[test]
fn rollback_and_stale_writers() -> Result<()> {
    let temp = Temp::new();
    let path = temp.0.join("world.sqlite");
    let mut s = Session::open(&path, Some(terrain()))?;
    s.save(state(5.))?;
    let saved = s.header.clone();
    s.db.execute_batch(
        "CREATE TEMP TRIGGER fail AFTER UPDATE ON world BEGIN SELECT RAISE(ABORT,'test'); END;",
    )?;
    assert!(s.save(state(10.)).is_err());
    assert_eq!(s.header, saved);
    assert_eq!(inspect(&path)?, saved);
    s.db.execute_batch("DROP TRIGGER fail")?;
    assert!(s.save(state(f32::NAN)).is_err());
    s.save(state(15.))?;
    let current = s.header.clone();
    s.header = saved;
    assert!(s.save(state(20.)).is_err());
    s.header = current.clone();
    s.header.id[0] ^= 1;
    assert!(s.save(state(20.)).is_err());
    assert_eq!(inspect(&path)?, current);
    Ok(())
}

#[test]
fn restore_checks_identity_preserves_current_and_advances_revision() -> Result<()> {
    let temp = Temp::new();
    let path = temp.0.join("world.sqlite");
    let old = temp.0.join("old.sqlite");
    let before = temp.0.join("before.sqlite");
    let other = temp.0.join("other.sqlite");
    let mut s = Session::open(&path, Some(terrain()))?;
    s.save(state(5.))?;
    s.backup(&old)?;
    s.save(state(10.))?;
    let current = s.header.clone();
    assert!(s.backup(&old).is_err());
    drop(Session::open(&other, Some(terrain()))?);
    assert!(s.restore(&other, &before).is_err());
    fs::write(&other, b"broken")?;
    assert!(s.restore(&other, &before).is_err());
    assert!(!before.exists());
    assert!(s.restore(&old, &old).is_err());
    assert_eq!(inspect(&path)?, current);
    s.restore(&old, &before)?;
    assert_eq!(inspect(&before)?, current);
    assert_eq!(s.header.progress, state(5.));
    assert_eq!(s.header.revision, 3);
    assert_eq!(inspect(&old)?.revision, 1);
    Ok(())
}

#[test]
fn invalid_headers_do_not_start_sessions() -> Result<()> {
    let temp = Temp::new();
    for (i, sql) in [
        "PRAGMA application_id=0",
        "PRAGMA user_version=42",
        "PRAGMA user_version=3",
        "DROP TABLE block_entities",
        "UPDATE world SET bag=x'00'",
        "DROP TABLE world",
        "DROP TABLE sections",
        "DROP TABLE spatial_revisions",
        "DELETE FROM world",
        "UPDATE world SET progress=x'00'",
        "UPDATE world SET definition=x'00'",
        "PRAGMA ignore_check_constraints=ON;UPDATE world SET world_id=x'00'",
        "PRAGMA ignore_check_constraints=ON;UPDATE world SET revision=-1",
    ]
    .iter()
    .enumerate()
    {
        let path = temp.0.join(format!("{i}.sqlite"));
        let s = Session::open(&path, Some(terrain()))?;
        s.db.execute_batch(sql)?;
        drop(s);
        let original = fs::read(&path)?;
        assert!(
            inspect(&path)
                .unwrap_err()
                .to_string()
                .contains(&path.display().to_string())
        );
        assert!(Session::open(&path, None).is_err());
        assert_eq!(original, fs::read(path)?);
    }
    Ok(())
}

#[test]
fn failed_commit_is_retryable_and_revision_never_wraps() -> Result<()> {
    let temp = Temp::new();
    let path = temp.0.join("world.sqlite");
    let mut s = Session::open(&path, Some(terrain()))?;
    let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    reader.execute_batch("BEGIN")?;
    let old = read(&reader)?;
    s.db.busy_timeout(std::time::Duration::ZERO)?;
    assert!(s.save(state(1.)).is_err());
    assert_eq!(s.header, old);
    reader.execute_batch("COMMIT")?;
    assert_eq!(read(&reader)?, old);
    s.save(state(1.))?;
    assert_eq!(read(&reader)?, s.header);
    s.db.execute("UPDATE world SET revision=?", [i64::MAX])?;
    drop(s);
    let mut s = Session::open(&path, None)?;
    assert!(s.save(state(2.)).is_err());
    assert_eq!(read(&reader)?, s.header);
    Ok(())
}

#[test]
fn restoring_newer_snapshot_skips_its_revision() -> Result<()> {
    let temp = Temp::new();
    let path = temp.0.join("world.sqlite");
    let older = temp.0.join("older.sqlite");
    let before = temp.0.join("before.sqlite");
    let mut s = Session::open(&path, Some(terrain()))?;
    s.backup(&older)?;
    s.save(state(45.))?;
    drop(s);
    let mut target = Session::open(&older, None)?;
    target.restore(&path, &before)?;
    assert_eq!(target.header.progress, state(45.));
    assert_eq!(target.header.revision, 2);
    assert_eq!(inspect(&before)?.revision, 0);
    Ok(())
}

mod voxels;
