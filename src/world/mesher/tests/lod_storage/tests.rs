use super::*;
use db::Key;
use rusqlite::Connection;

fn fixture() -> Mesh {
    Mesh {
        vertices: vec![[0, 0, 0], [16, 2048, 0], [0, 0, 16], [16, 0, 16]],
        triangles: vec![[0, 1, 2], [1, 3, 2]],
        materials: vec![block::STONE, block::GRASS],
    }
}

#[test]
fn lod_storage_validates_records() {
    for mesh in [Mesh::default(), fixture()] {
        for delta in [false, true] {
            let raw = encode(&mesh, 16, delta);
            assert_eq!(decode(&raw, 16).unwrap(), mesh);
            for i in 0..raw.len() {
                assert!(decode(&raw[..i], 16).is_err());
            }
            assert!(decode(&raw, 32).is_err());
            assert!(decode(&[&raw[..], &[1]].concat(), 16).is_err());
            let z = compress(&raw, Compression::fast());
            assert_eq!(unpack(&z, raw.len(), 16).unwrap(), mesh);
            for i in 0..z.len() {
                assert!(unpack(&z[..i], raw.len(), 16).is_err());
            }
            for size in [raw.len() - 1, raw.len() + 1, MAX_BYTES + 1] {
                assert!(unpack(&z, size, 16).is_err());
            }
            assert!(unpack(&[&z[..], &[0]].concat(), raw.len(), 16).is_err());
        }
    }
    let raw = encode(&fixture(), 16, false);
    for offset in [0, 4, 5, 8, 15, 16, 18, 29, 53, raw.len() - 1] {
        let mut bad = raw.clone();
        bad[offset] = 255;
        assert!(decode(&bad, 16).is_err(), "byte {offset}");
    }
}

#[test]
fn lod_storage_reopens_and_rejects_stale_writes() {
    let path = std::env::temp_dir().join(format!("lod-{:x}.sqlite", getrandom::u64().unwrap()));
    let key = Key(2, -1, 2);
    let db = Connection::open(&path).unwrap();
    db::create(&db, false, 4096);
    let raw = encode(&fixture(), 16, true);
    let z = compress(&raw, Compression::fast());
    assert_eq!(db::put(&db, key, 2, raw.len(), &z), 1);
    assert_eq!(db::put(&db, key, 1, 0, &[]), 0);
    drop(db);
    let db = Connection::open(&path).unwrap();
    assert_eq!(db::get(&db, key, 2).unwrap(), Some(fixture()));
    assert_eq!(db::get(&db, key, 3).unwrap(), None);
    assert_eq!(db::get(&db, Key(3, -1, 2), 2).unwrap(), None);
    let empty = encode(&Mesh::default(), 16, true);
    db::put(
        &db,
        key,
        3,
        empty.len(),
        &compress(&empty, Compression::fast()),
    );
    assert_eq!(db::get(&db, key, 3).unwrap(), Some(Mesh::default()));
    db::put(&db, key, 4, 5, &[0]);
    assert!(db::get(&db, key, 4).is_err());
    drop(db);
    std::fs::remove_file(path).unwrap();
}
