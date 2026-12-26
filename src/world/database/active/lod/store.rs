use super::{Mesh, Node, Quad, Result};
use crate::world::{
    binary::{Reader, Writer},
    block,
};
use rusqlite::{Connection, params};
use std::{collections::BTreeSet, path::Path};

const LIMIT: usize = 1 << 18;
pub(super) fn encode(mesh: &Mesh) -> Result<Vec<u8>> {
    if mesh.len() > LIMIT {
        return Err("网格超出缓存预算".into());
    }
    let palette: Vec<_> = mesh
        .iter()
        .map(|q| q.id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut w = Writer::new(16 + mesh.len() * 14);
    w.bytes(b"MLQD");
    w.u8(1);
    w.u32(mesh.len() as u32);
    w.u8(palette.len().try_into()?);
    for &id in &palette {
        let name = block::info(id).name;
        w.u8(name.len().try_into()?);
        w.bytes(name.as_bytes());
    }
    for q in mesh {
        w.u8(q.face);
        w.u8(palette.binary_search(&q.id).unwrap() as u8);
        for v in q.lo.into_iter().chain(q.hi) {
            w.u16(v);
        }
    }
    Ok(w.finish())
}
pub(super) fn decode(data: &[u8], side: u16, height: u16) -> Result<Mesh> {
    let mut r = Reader::new(data);
    if r.take(4)? != b"MLQD" || r.u8()? != 1 {
        return Err("未知网格格式".into());
    }
    let n = r.u32()? as usize;
    let colors = r.u8()? as usize;
    if n > LIMIT || colors > n || (colors == 0) != (n == 0) {
        return Err("非法网格大小".into());
    }
    let mut palette = vec![];
    for _ in 0..colors {
        let len = r.u8()? as usize;
        let id = block::id_named(std::str::from_utf8(r.take(len)?)?).ok_or("未知材质")?;
        if id == block::AIR || palette.contains(&id) {
            return Err("非法网格材质".into());
        }
        palette.push(id);
    }
    let mut mesh = Vec::with_capacity(n);
    for _ in 0..n {
        let face = r.u8()?;
        let id = *palette.get(r.u8()? as usize).ok_or("材质索引越界")?;
        let lo = [r.u16()?, r.u16()?, r.u16()?];
        let hi = [r.u16()?, r.u16()?, r.u16()?];
        for (i, limit) in [side, height, side].into_iter().enumerate() {
            if face >= 6
                || hi[i] > limit
                || lo[i] > hi[i]
                || (hi[i] == lo[i]) != (i == usize::from(face / 2))
            {
                return Err("非法矩形".into());
            }
        }
        mesh.push(Quad { face, id, lo, hi });
    }
    r.finish()?;
    Ok(mesh)
}

#[derive(Clone, Copy)]
pub(super) struct Source {
    pub world: [u8; 16],
    pub epoch: i64,
    pub revision: i64,
}
impl Source {
    fn checksum(self, key: Node, data: &[u8]) -> u32 {
        let mut crc = flate2::Crc::new();
        crc.update(&self.world);
        crc.update(&self.epoch.to_le_bytes());
        crc.update(&self.revision.to_le_bytes());
        crc.update(&key.depth.to_le_bytes());
        crc.update(&key.p.x.to_le_bytes());
        crc.update(&key.p.z.to_le_bytes());
        crc.update(data);
        crc.sum()
    }
}
pub(super) fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lod_quads(
        depth INTEGER,x INTEGER,z INTEGER,world BLOB NOT NULL,epoch INTEGER NOT NULL,
        revision INTEGER NOT NULL,checksum INTEGER NOT NULL,payload BLOB NOT NULL,
        PRIMARY KEY(depth,x,z)) STRICT;",
    )?;
    Ok(db)
}
pub(super) fn get(db: &Connection, k: Node, s: Source, height: u16) -> Result<Option<Mesh>> {
    let sql = "SELECT payload,checksum FROM lod_quads WHERE depth=? AND x=? AND z=?
        AND world=? AND epoch=? AND revision=? AND length(payload)<=?";
    let key = params![
        k.depth,
        k.p.x,
        k.p.z,
        s.world,
        s.epoch,
        s.revision,
        LIMIT * 14 + 65536
    ];
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query(key)?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let bytes = row.get_ref(0)?.as_blob()?;
    if i64::from(s.checksum(k, bytes)) != row.get::<_, i64>(1)? {
        return Ok(None);
    }
    Ok(decode(bytes, k.side(), height).ok())
}
pub(super) fn put(db: &Connection, k: Node, s: Source, mesh: &Mesh) -> Result<()> {
    let bytes = encode(mesh)?;
    db.execute(
        "INSERT OR REPLACE INTO lod_quads VALUES(?,?,?,?,?,?,?,?)",
        params![
            k.depth,
            k.p.x,
            k.p.z,
            s.world,
            s.epoch,
            s.revision,
            s.checksum(k, &bytes),
            bytes
        ],
    )?;
    Ok(())
}

#[test]
fn codec_rejects_truncation_trailing_data_invalid_faces_and_out_of_range_geometry() -> Result<()> {
    let mesh = vec![Quad {
        face: 2,
        id: block::STONE,
        lo: [0, 10, 0],
        hi: [16, 10, 16],
    }];
    let data = encode(&mesh)?;
    assert_eq!(decode(&data, 16, 1024)?, mesh);
    for end in 0..data.len() {
        assert!(decode(&data[..end], 16, 1024).is_err());
    }
    assert!(decode(&data, 8, 1024).is_err());
    assert!(decode(&data, 16, 9).is_err());
    for (offset, value) in [(14, 6), (13, 1), (14, 0)] {
        let mut bad = data.clone();
        bad[data.len() - offset] = value;
        assert!(decode(&bad, 16, 1024).is_err());
    }
    let mut bad = data;
    bad.push(0);
    assert!(decode(&bad, 16, 1024).is_err());
    Ok(())
}
