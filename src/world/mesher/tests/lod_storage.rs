//! Experimental cache record for integer LOD surfaces, isolated from saved worlds.
use super::*;
use crate::world::binary::{Reader, Writer};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::io::Write;
mod bench;
pub(in crate::world) use bench::progressive;
mod db;
mod tests;

type Point = [u16; 3];
#[derive(Debug, PartialEq, Eq, Default)]
struct Mesh {
    vertices: Vec<Point>,
    triangles: Vec<[u16; 3]>,
    materials: Vec<BlockId>,
}
const MAX_FACES: usize = 131072;
const MAX_BYTES: usize = 2 * 1024 * 1024;

fn encode(mesh: &Mesh, side: u16, delta: bool) -> Vec<u8> {
    let mut w = Writer::new(0);
    assert!(mesh.vertices.len() <= 65536 && mesh.triangles.len() <= MAX_FACES);
    assert_eq!(mesh.materials.len(), mesh.triangles.len());
    let palette: Vec<_> = mesh
        .materials
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(palette.len() <= 255);
    w.bytes(b"LMES");
    w.u8(1);
    w.u8(delta as u8);
    w.u16(side);
    w.u32(mesh.vertices.len() as u32);
    w.u32(mesh.triangles.len() as u32);
    w.u8(palette.len() as u8);
    for &id in &palette {
        let name = block::info(id).name;
        assert_eq!(block::id_named(name), Some(id));
        w.u8(name.len().try_into().unwrap());
        w.bytes(name.as_bytes());
    }
    // Compare ordinary little-endian words against separate low/high delta byte streams.
    let words = mesh
        .vertices
        .iter()
        .flatten()
        .chain(mesh.triangles.iter().flatten());
    if delta {
        let mut previous = [0u16; 4];
        let mut high = Vec::new();
        for (i, &v) in words.enumerate() {
            let slot = if i < mesh.vertices.len() * 3 {
                i % 3
            } else {
                3
            };
            let [lo, hi] = v.wrapping_sub(previous[slot]).to_le_bytes();
            previous[slot] = v;
            w.u8(lo);
            high.push(hi);
        }
        w.bytes(&high);
    } else {
        for &v in words {
            w.u16(v);
        }
    }
    if palette.len() > 1 {
        for id in &mesh.materials {
            w.u8(palette.binary_search(id).unwrap() as u8);
        }
    }
    w.finish()
}

fn decode(data: &[u8], side: u16) -> Result<Mesh, String> {
    let mut r = Reader::new(data);
    if r.take(4)? != b"LMES" || r.u8()? != 1 {
        return Err("invalid mesh header".into());
    }
    let flags = r.u8()?;
    if flags > 1 || r.u16()? != side || !side.is_power_of_two() {
        return Err("invalid layout".into());
    }
    let nv = r.u32()? as usize;
    let nt = r.u32()? as usize;
    let n = r.u8()? as usize;
    if nv > 65536 || nt > MAX_FACES || (nt == 0) != (nv == 0) || (n == 0) != (nt == 0) || n > nt {
        return Err("invalid mesh counts".into());
    }
    let mut palette = Vec::new();
    for _ in 0..n {
        let len = r.u8()? as usize;
        let name = std::str::from_utf8(r.take(len)?).map_err(|e| e.to_string())?;
        let id = block::id_named(name).ok_or("unknown material")?;
        if id == block::AIR || palette.contains(&id) {
            return Err("invalid palette".into());
        }
        palette.push(id);
    }
    let count = (nv + nt) * 3;
    let words = r.take(count * 2)?;
    let ids = if n > 1 { r.take(nt)? } else { &[] };
    r.finish()?;
    let mut previous = [0u16; 4];
    let mut triple = |i: usize| {
        std::array::from_fn(|axis| {
            let j = i * 3 + axis;
            if flags == 0 {
                return u16::from_le_bytes([words[j * 2], words[j * 2 + 1]]);
            }
            let slot = if i < nv { axis } else { 3 };
            previous[slot] =
                previous[slot].wrapping_add(u16::from_le_bytes([words[j], words[count + j]]));
            previous[slot]
        })
    };
    let mut mesh = Mesh::default();
    mesh.vertices.reserve(nv);
    mesh.triangles.reserve(nt);
    mesh.materials.reserve(nt);
    for i in 0..nv {
        let p: Point = triple(i);
        if p[0] > side || p[2] > side || p[1] as usize > crate::units::MAX_WORLD_HEIGHT {
            return Err("vertex outside node".into());
        }
        mesh.vertices.push(p);
    }
    for i in 0..nt {
        let t = triple(nv + i);
        if t.iter().any(|&v| v as usize >= nv) || t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return Err("invalid triangle".into());
        }
        mesh.triangles.push(t);
        let index = if n == 1 { 0 } else { ids[i] as usize };
        mesh.materials
            .push(*palette.get(index).ok_or("palette index")?);
    }
    Ok(mesh)
}

fn compress(raw: &[u8], level: Compression) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), level);
    z.write_all(raw).unwrap();
    z.finish().unwrap()
}

fn unpack(blob: &[u8], size: usize, side: u16) -> Result<Mesh, String> {
    if size > MAX_BYTES {
        return Err("mesh too large".into());
    }
    let mut bytes = vec![0; size + 1];
    let mut z = Decompress::new(true);
    let status = z
        .decompress(blob, &mut bytes, FlushDecompress::Finish)
        .map_err(|e| e.to_string())?;
    if status != Status::StreamEnd
        || z.total_in() != blob.len() as u64
        || z.total_out() != size as u64
    {
        return Err("invalid compressed size".into());
    }
    decode(&bytes[..size], side)
}
