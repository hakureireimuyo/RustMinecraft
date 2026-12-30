use super::*;
use crate::world::{block, coords::ChunkPos, source::TerrainSource, terrain::TerrainConfig};
use mc_voxel::CubeBlocks;
const A: ChunkPos = ChunkPos::new(-1, 0);
const B: ChunkPos = ChunkPos::new(0, 0);
fn open(tmp: &Temp) -> Result<Session> {
    Session::open(&tmp.0.join("world.sqlite"), Some(terrain()))
}
fn scalar(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn rejects_orphans_and_mismatched_owners_even_with_valid_section_checksums() -> Result<()> {
    for key in ["door", "bench"] {
        let dir = Temp::new();
        let mut session = open(&dir)?;
        let root = [-1, 15, 1];
        let object = block::StateId::from_command(key).unwrap();
        let ([dx, dy, dz], member) = object.members()[0];
        let child = [root[0] + dx, root[1] + dy, root[2] + dz];
        let child_chunk = ChunkPos::from_block(child[0], child[2]);
        let mut parent = Voxels::empty(&session.header, A)?;
        parent.set_state(root, object)?;
        // Deliberately bypass the planner to construct structurally corrupt, checksum-valid data.
        session.save_chunks(state(1.), std::slice::from_mut(&mut parent))?;
        assert!(session.load(A).is_err());
        parent.set_state(root, block::StateId::AIR)?;
        let mut batch = vec![parent];
        if child_chunk != A {
            batch.push(Voxels::empty(&session.header, B)?);
        }
        batch.last_mut().unwrap().set_state(child, member)?;
        session.save_chunks(state(2.), &mut batch)?;
        assert!(session.load(child_chunk).is_err());
        assert!(super::super::chunks::verify(&session.db, &session.header).is_err());
    }
    Ok(())
}

#[test]
fn palette_roundtrips_and_rejects_invalid_data() -> Result<()> {
    assert!(section::encode(&CubeBlocks::uniform(block::AIR))?.is_none());
    let stone = CubeBlocks::uniform(block::STONE);
    assert_eq!(section::decode(&section::encode(&stone)?.unwrap())?, stone);
    for n in [2, 3, 4, 5, 9, block::names().count()] {
        let cube = CubeBlocks::from_fn(16, |[x, y, z]| (((y * 16 + z) * 16 + x) % n) as u16)?;
        let data = section::encode(&cube)?.unwrap();
        assert_eq!(section::decode(&data)?, cube);
        let header = 8 + block::StateId::all()
            .take(n)
            .map(|s| s.resolve().key.len() + 1)
            .sum::<usize>();
        assert_eq!(data.len(), header + 512 * (n - 1).ilog2() as usize + 512);
        for i in [0, 4, 5, 6, 8, 9, header] {
            let mut bad = data.clone();
            bad[i] = 255;
            assert!(section::decode(&bad).is_err());
        }
        assert!(section::decode(&data[..data.len() - 1]).is_err());
        assert!(section::decode(&[&data[..], &[0]].concat()).is_err());
    }
    Ok(())
}

#[test]
fn real_chunk_reopens_and_only_changed_sections_are_written() -> Result<()> {
    let tmp = Temp::new();
    let mut s = open(&tmp)?;
    let mut config = TerrainConfig::from_seed(42)
        .with_height(1024)
        .with_biome(Some(Biome::Steppe));
    config.persistence = 0.6;
    let chunk = TerrainSource::new(config, Algorithm::Natural.map_kind()).generate_chunk(A);
    let mut batch = [Voxels::generated(&s.header, A, &chunk)?];
    s.save_chunks(state(1.), &mut batch)?;
    println!(
        "real chunk: sections={} payload_bytes={} sqlite_bytes={}",
        scalar(&s.db, "SELECT count(*) FROM sections"),
        scalar(&s.db, "SELECT sum(length(payload)) FROM sections"),
        s.path.metadata()?.len()
    );
    let path = s.path.clone();
    drop(s);
    let mut s = Session::open(&path, None)?;
    let mut batch = [s.load(A)?.unwrap()];
    for y in 0..1024 {
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(
                    batch[0].get([x - 16, y, z])?,
                    chunk.get(x as usize, y as usize, z as usize)
                );
            }
        }
    }
    let old = batch[0].clone();
    let p = [-1, 0, 0];
    let id = if old.get(p)? == block::SNOW {
        block::STONE
    } else {
        block::SNOW
    };
    s.db.execute_batch("CREATE TEMP TRIGGER unchanged BEFORE UPDATE ON sections WHEN NEW.sy<>0 BEGIN SELECT RAISE(ABORT,'unrelated layer'); END;")?;
    batch[0].set(p, id)?;
    s.save_chunks(state(2.), &mut batch)?;
    assert_eq!(s.load(A)?.unwrap().get(p)?, id);
    assert!(s.save_chunks(state(3.), &mut [old]).is_err());
    assert!(!batch[0].set(p, id)?);
    batch[0].set(p, block::AIR)?;
    batch[0].set(p, id)?;
    s.save_chunks(state(4.), &mut batch)?;
    s.save(state(5.))?;
    assert_eq!(batch[0].revision, Some(2));
    assert_eq!(
        scalar(&s.db, "SELECT max(revision) FROM spatial_revisions"),
        2
    );
    Ok(())
}

#[test]
fn generated_air_survives_last_block_removal() -> Result<()> {
    let tmp = Temp::new();
    let mut def = terrain();
    if let Definition::Terrain { height, .. } = &mut def {
        *height = 2048;
    }
    let mut s = Session::open(&tmp.0.join("world.sqlite"), Some(def))?;
    assert!(s.load(A)?.is_none());
    let mut batch = [Voxels::empty(&s.header, A)?];
    assert!(batch[0].set([0, 0, 0], block::STONE).is_err());
    assert!(batch[0].get([-1, 2048, 0]).is_err());
    assert!(!batch[0].set([-1, 2047, 0], block::AIR)?);
    assert!(batch[0].cubes.is_empty() && batch[0].dirty.is_empty());
    s.save_chunks(state(1.), &mut batch)?;
    assert!(s.load(A)?.unwrap().cubes.is_empty());
    let p = [-1, 2047, 0];
    batch[0].set(p, block::SAND)?;
    s.save_chunks(state(2.), &mut batch)?;
    assert_eq!(s.load(A)?.unwrap().get(p)?, block::SAND);
    batch[0].set(p, block::AIR)?;
    s.save_chunks(state(3.), &mut batch)?;
    assert!(batch[0].cubes.is_empty() && batch[0].dirty.is_empty());
    assert_eq!(scalar(&s.db, "SELECT count(*) FROM sections"), 0);
    assert!(s.load(A)?.unwrap().cubes.is_empty());
    assert!(
        s.save_chunks(state(4.), &mut [Voxels::empty(&s.header, A)?])
            .is_err()
    );
    Ok(())
}

#[test]
fn cross_chunk_failure_preserves_dirty_batch_and_spatial_versions() -> Result<()> {
    let tmp = Temp::new();
    let mut s = open(&tmp)?;
    let mut batch = [Voxels::empty(&s.header, A)?, Voxels::empty(&s.header, B)?];
    batch[0].set([-1, 80, 0], block::SNOW)?;
    batch[1].set([0, 80, 0], block::SAND)?;
    s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON spatial_revisions BEGIN SELECT RAISE(ABORT,'index'); END;")?;
    assert!(s.save_chunks(state(8.), &mut batch).is_err());
    assert!(s.load(A)?.is_none() && s.load(B)?.is_none());
    assert_eq!(inspect(&s.path)?.revision, 0);
    assert!(
        batch
            .iter()
            .all(|c| c.dirty.contains(&5) && c.revision.is_none())
    );
    s.db.execute_batch("DROP TRIGGER fail")?;
    s.save_chunks(state(8.), &mut batch)?;
    assert_eq!(
        scalar(
            &s.db,
            "SELECT count(*) FROM spatial_revisions WHERE depth=1 AND x IN(-1,0) AND z=0"
        ),
        2
    );
    assert_eq!(s.load(A)?.unwrap().get([-1, 80, 0])?, block::SNOW);
    assert_eq!(s.load(B)?.unwrap().get([0, 80, 0])?, block::SAND);
    Ok(())
}

#[test]
fn restoration_replaces_voxels_and_invalidates_old_snapshots() -> Result<()> {
    let tmp = Temp::new();
    let mut s = open(&tmp)?;
    let snapshot = tmp.0.join("snapshot.sqlite");
    let before = tmp.0.join("before.sqlite");
    let mut a = Voxels::empty(&s.header, A)?;
    let p = [-1, 80, 0];
    a.set(p, block::STONE)?;
    s.save_chunks(state(1.), std::slice::from_mut(&mut a))?;
    s.backup(&snapshot)?;
    a.set(p, block::SNOW)?;
    let mut batch = [a, Voxels::empty(&s.header, B)?];
    s.save_chunks(state(2.), &mut batch)?;
    assert_eq!(s.source_revision(B, 1)?, (0, Some(2)));
    let pending = Voxels::empty(&s.header, ChunkPos::new(4, 0))?;
    s.restore(&snapshot, &before)?;
    assert_eq!(s.header.progress, state(1.));
    assert_eq!(s.load(A)?.unwrap().get(p)?, block::STONE);
    assert!(s.load(B)?.is_none());
    assert_eq!(s.source_revision(A, 1)?, (3, Some(3)));
    assert_eq!(s.source_revision(B, 1)?, (3, None));
    assert!(s.save_chunks(state(3.), &mut [pending]).is_err());
    let saved = Session::open(&before, None)?;
    assert_eq!(saved.load(A)?.unwrap().get(p)?, block::SNOW);
    assert!(saved.load(B)?.is_some());
    Ok(())
}

#[test]
fn damaged_sections_never_fall_back_to_generation_or_partial_restore() -> Result<()> {
    let tmp = Temp::new();
    let mut s = open(&tmp)?;
    let mut a = Voxels::empty(&s.header, A)?;
    a.set([-1, 16, 0], block::GRASS)?;
    s.save_chunks(state(1.), &mut [a])?;
    for (index, sql) in [
        "DELETE FROM sections",
        "UPDATE sections SET payload=x'00'",
        "UPDATE sections SET sy=7",
        "UPDATE chunks SET mask=zeroblob(16)",
        "UPDATE chunks SET generation=-1",
    ]
    .iter()
    .enumerate()
    {
        let path = tmp.0.join(format!("bad{index}.sqlite"));
        s.backup(&path)?;
        let bad = Session::open(&path, None)?;
        bad.db.execute_batch(sql)?;
        if index == 1 {
            assert_eq!(bad.source_revision(A, 0)?, (0, Some(1)));
            assert_eq!(bad.source_revision(A, 1)?, (0, Some(1)));
        }
        assert!(bad.load(A).is_err());
        drop(bad);
        assert!(
            s.restore(&path, &tmp.0.join(format!("before{index}.sqlite")))
                .is_err()
        );
        assert_eq!(inspect(&s.path)?.revision, 1);
        assert_eq!(s.load(A)?.unwrap().get([-1, 16, 0])?, block::GRASS);
    }
    Ok(())
}

#[test]
fn sibling_revisions_are_coalesced_and_failed_edits_stay_dirty() -> Result<()> {
    let tmp = Temp::new();
    let mut s = open(&tmp)?;
    let mut batch = [
        Voxels::empty(&s.header, B)?,
        Voxels::empty(&s.header, ChunkPos::new(1, 1))?,
    ];
    batch[0].set([0, 0, 0], block::STONE)?;
    s.db.execute_batch("CREATE TEMP TABLE writes(depth INTEGER PRIMARY KEY);
        CREATE TEMP TRIGGER count_ancestors BEFORE INSERT ON spatial_revisions BEGIN INSERT INTO writes VALUES(NEW.depth);END;")?;
    s.save_chunks(state(1.), &mut batch)?;
    assert_eq!(s.source_revision(B, 1)?, (0, Some(1)));
    s.db.execute_batch("DROP TRIGGER count_ancestors; DELETE FROM sections")?;
    batch[0].set([0, 0, 0], block::SNOW)?;
    assert!(s.save_chunks(state(2.), &mut batch).is_err());
    assert_eq!(s.header.progress, state(1.));
    assert_eq!(batch[0].get([0, 0, 0])?, block::SNOW);
    assert!(batch[0].dirty.contains(&0));
    assert!(s.load(B).is_err());
    Ok(())
}

#[test]
fn furnace_palette_stores_one_key_per_direction_and_two_bits_per_voxel() -> Result<()> {
    let keys = [
        "furnace[facing=east]",
        "furnace[facing=west]",
        "furnace[facing=north]",
        "furnace[facing=south]",
    ];
    let states = keys.map(|key| block::StateId::from_key(key).unwrap());
    let cube = CubeBlocks::dense(16, states.into_iter().cycle().take(4096).collect())?;
    let bytes = section::encode(&cube)?.unwrap();
    let mut header = b"MCVS\x02\x02\x04\x00".to_vec();
    for key in keys {
        header.push(key.len() as u8);
        header.extend_from_slice(key.as_bytes());
    }
    assert!(bytes.starts_with(&header));
    // Slots 0, 1, 2, 3 in first-seen order, packed from the low bits upwards.
    assert_eq!(&bytes[header.len()..], &[0b11_10_01_00; 1024]);
    assert_eq!(section::decode(&bytes)?, cube);
    Ok(())
}

#[test]
fn state_palette_validates_keys_version_and_every_truncation() -> Result<()> {
    let states: Vec<_> = block::StateId::all().collect();
    let cube = CubeBlocks::dense(16, states.iter().copied().cycle().take(4096).collect())?;
    let bytes = section::encode(&cube)?.unwrap();
    assert_eq!(section::decode(&bytes)?, cube);
    for len in 0..bytes.len() {
        assert!(section::decode(&bytes[..len]).is_err());
    }
    let mut old = bytes;
    old[4] = 1;
    assert!(section::decode(&old).is_err());
    for key in [
        "furnace",
        "furnace[facing=up]",
        "furnace[facing=east,facing=west]",
        "glowstone",
        "glowstone[lit=false,lit=true]",
        "stone[lit=true]",
    ] {
        let mut data = b"MCVS\x02\0\x01\0".to_vec();
        data.push(key.len() as u8);
        data.extend_from_slice(key.as_bytes());
        assert!(section::decode(&data).is_err());
    }
    Ok(())
}
