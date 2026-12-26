use super::*;
use db::Key;
use rusqlite::Connection;
use std::collections::BTreeMap;
pub(in crate::world) mod progressive;
mod source;
mod transfer;

fn median_us(mut work: impl FnMut()) -> f64 {
    work();
    let mut times = vec![];
    for _ in 0..11 {
        let start = Instant::now();
        work();
        times.push(start.elapsed());
    }
    times.sort();
    times[5].as_secs_f64() * 1e6
}

fn database(
    rows: &[(Key, Mesh)],
    compact: bool,
    delta: bool,
    compression: Compression,
    mixed: bool,
    page: u32,
) {
    let path =
        std::env::temp_dir().join(format!("lod-bench-{:x}.sqlite", getrandom::u64().unwrap()));
    let mut db = Connection::open(&path).unwrap();
    db::create(&db, compact, page);
    let mut records = vec![];
    for (key, mesh) in rows {
        let bytes = encode(mesh, 16 << (key.0 - 2), delta);
        records.push((*key, bytes.len(), compress(&bytes, compression)));
    }
    let tx = db.transaction().unwrap();
    for (key, size, blob) in &records {
        db::put(&tx, *key, 1, *size, blob);
    }
    tx.commit().unwrap();
    drop(db);
    let size = path.metadata().unwrap().len();
    let mut db = Connection::open(&path).unwrap();
    for (key, mesh) in rows {
        assert_eq!(db::get(&db, *key, 1).unwrap().as_ref(), Some(mesh));
    }
    let us = median_us(|| {
        for (key, _) in rows {
            black_box(db::get(&db, *key, 1).unwrap().unwrap());
        }
    });
    // Repeat the same region at distinct keys to isolate page packing from terrain variation.
    let tx = db.transaction().unwrap();
    for copy in 1..64 {
        for &(Key(l, x, z), raw, ref blob) in &records {
            let key = Key(l, x + copy * (4 >> (l - 2)), z);
            assert_eq!(db::put(&tx, key, 1, raw, blob), 1);
        }
    }
    tx.commit().unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM lod", [], |r| r.get::<_, usize>(0))
            .unwrap(),
        rows.len() * 64
    );
    drop(db);
    let large = path.metadata().unwrap().len();
    println!(
        "db page={page} mixed={mixed} file64={large} without_rowid={compact} delta={delta} z={compression:?} file={size} warm_all_us={us:.1}"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "requires Python 3 and libmeshoptimizer.so.2d (0.20)"]
fn lod_storage_benchmark() {
    let world = source::world();
    let mut rows = source::generate(|x, z| source::terrain(&world, x, z, true));
    for mixed in [false, true] {
        if mixed {
            for (_, mesh) in &mut rows {
                for (t, id) in mesh.triangles.iter().zip(&mut mesh.materials) {
                    let [x, y, z] = mesh.vertices[t[0] as usize];
                    *id = [block::STONE, block::GRASS, block::SNOW, block::SAND]
                        [usize::from((x + 3 * y + 5 * z) % 4)];
                }
            }
        }
        for delta in [false, true] {
            for compression in [Compression::fast(), Compression::default()] {
                for level in 2..=4 {
                    let side = 16 << (level - 2);
                    let mut raw = 0;
                    let mut faces = 0;
                    let mut blobs = vec![];
                    for (key, mesh) in rows.iter().filter(|(k, _)| k.0 == level) {
                        let bytes = encode(mesh, side, delta);
                        let z = compress(&bytes, compression);
                        assert_eq!(&unpack(&z, bytes.len(), side).unwrap(), mesh, "{key:?}");
                        raw += bytes.len();
                        faces += mesh.triangles.len();
                        blobs.push((bytes, z));
                    }
                    let stored: usize = blobs.iter().map(|(_, z)| z.len()).sum();
                    let us = median_us(|| {
                        for (b, z) in &blobs {
                            black_box(unpack(z, b.len(), side).unwrap());
                        }
                    });
                    let raw_us = median_us(|| {
                        for (b, _) in &blobs {
                            black_box(decode(b, side).unwrap());
                        }
                    });
                    println!(
                        "mixed={mixed} delta={delta} z={compression:?} L{level} faces={faces} raw={raw} stored={stored} decode_us={us:.1} raw_us={raw_us:.1}"
                    );
                }
                for compact in [false, true] {
                    database(&rows, compact, delta, compression, mixed, 4096);
                    if !compact && delta && compression == Compression::default() {
                        for page in [1024, 2048, 8192, 16384] {
                            database(&rows, compact, delta, compression, mixed, page);
                        }
                    }
                }
            }
        }
    }
}
