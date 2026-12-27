//! Sparse root records and the single player's finite inventory.
use super::{Result, Voxels};
use crate::world::{
    binary::{Reader, Writer},
    block::EntityKind,
    coords::ChunkPos,
};
use mc_simulation::{Bag, Cell, Furnace, Item, Slot, Stack};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;

pub(super) const TABLE: &str = "
CREATE TABLE block_entities(
    cx INTEGER, cz INTEGER, x INTEGER, y INTEGER, z INTEGER, payload BLOB NOT NULL,
    PRIMARY KEY(cx,cz,x,y,z),
    FOREIGN KEY(cx,cz) REFERENCES chunks(cx,cz) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;";

pub(in crate::world) type Changes = BTreeMap<Cell, (Furnace, Furnace)>;

fn encode(magic: &[u8; 4], root: Option<Cell>, write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::new(64);
    w.bytes(magic);
    w.u8(1);
    write(&mut w);
    let payload = w.finish();
    let mut result = Writer::new(payload.len() + 4);
    result.bytes(&payload);
    result.u32(checksum(root, &payload));
    result.finish()
}

fn checksum(root: Option<Cell>, data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    for coordinate in root.into_iter().flatten() {
        crc.update(&coordinate.to_le_bytes());
    }
    crc.update(data);
    crc.sum()
}

fn decode<'a>(bytes: &'a [u8], magic: &[u8; 4], root: Option<Cell>) -> Result<Reader<'a>> {
    let mut r = Reader::new(bytes);
    let data = r.take(bytes.len().checked_sub(4).ok_or("容器记录被截断")?)?;
    if r.u32()? != checksum(root, data) {
        return Err("容器记录校验失败".into());
    }
    r.finish()?;
    let mut r = Reader::new(data);
    if r.take(4)? != magic || r.u8()? != 1 {
        return Err("未知容器格式或版本，请保留原库并另建世界".into());
    }
    Ok(r)
}

fn write_slot(w: &mut Writer, stack: Option<Stack>) {
    if let Some(s) = stack {
        let name = s.item().name();
        w.u8(name.len().try_into().expect("registered item name"));
        w.bytes(name.as_bytes());
        w.u8(s.count());
    } else {
        w.u8(0);
    }
}

fn read_slots<const N: usize>(r: &mut Reader<'_>) -> Result<[Option<Stack>; N]> {
    let mut slots = [None; N];
    for slot in &mut slots {
        let len = r.u8()?;
        if len != 0 {
            let name = std::str::from_utf8(r.take(len as usize)?)?;
            let item = Item::from_name(name).ok_or_else(|| format!("未知物品 {name}"))?;
            *slot = Some(Stack::new(item, r.u8()?)?);
        }
    }
    Ok(slots)
}

pub(super) fn encode_bag(bag: Bag) -> Vec<u8> {
    encode(b"MCBG", None, |w| {
        for &slot in bag.slots() {
            write_slot(w, slot);
        }
    })
}

pub(super) fn decode_bag(bytes: &[u8]) -> Result<Bag> {
    let mut r = decode(bytes, b"MCBG", None)?;
    let bag = Bag::from_slots(read_slots(&mut r)?);
    r.finish()?;
    Ok(bag)
}

fn encode_entity(cell: Cell, f: Furnace) -> Vec<u8> {
    encode(b"MCBE", Some(cell), |w| {
        w.bytes(b"furnace");
        for slot in Slot::ALL {
            write_slot(w, f.stack(slot));
        }
        w.u16(f.burn());
        w.u16(f.cook());
    })
}

fn decode_entity(cell: Cell, bytes: &[u8]) -> Result<Furnace> {
    let mut r = decode(bytes, b"MCBE", Some(cell))?;
    if r.take(7)? != b"furnace" {
        return Err("未知方块实体".into());
    }
    let f = Furnace::from_parts(read_slots(&mut r)?, r.u16()?, r.u16()?)?;
    r.finish()?;
    if f == Furnace::default() {
        return Err("空炉不应存在独立记录".into());
    }
    Ok(f)
}

pub(super) fn load(db: &Connection, chunk: &mut Voxels) -> Result<()> {
    let mut stmt =
        db.prepare_cached("SELECT x,y,z,payload FROM block_entities WHERE cx=? AND cz=?")?;
    let mut rows = stmt.query(params![chunk.pos.x, chunk.pos.z])?;
    while let Some(row) = rows.next()? {
        let cell = [row.get(0)?, row.get(1)?, row.get(2)?];
        let state = chunk.state(cell)?;
        if state.member_offset().is_some() || state.definition().entity != Some(EntityKind::Furnace)
        {
            return Err(format!("方块实体 {cell:?} 缺少对应的熔炉根").into());
        }
        let f = decode_entity(cell, row.get_ref(3)?.as_blob()?)?;
        if chunk.entities.insert(cell, f).is_some() {
            return Err("方块实体根重复".into());
        }
    }
    Ok(())
}

pub(super) fn write(db: &Connection, cell: Cell, old: Furnace, next: Furnace) -> Result<()> {
    let [x, y, z] = cell;
    let p = ChunkPos::from_block(x, z);
    let changed = if old == Furnace::default() {
        db.prepare_cached("INSERT INTO block_entities VALUES(?,?,?,?,?,?)")?
            .execute(params![p.x, p.z, x, y, z, encode_entity(cell, next)])?
    } else if next == Furnace::default() {
        db.prepare_cached(
            "DELETE FROM block_entities WHERE cx=? AND cz=? AND x=? AND y=? AND z=? AND payload=?",
        )?
        .execute(params![p.x, p.z, x, y, z, encode_entity(cell, old)])?
    } else {
        db.prepare_cached(
            "UPDATE block_entities SET payload=? WHERE cx=? AND cz=? AND x=? AND y=? AND z=? AND payload=?",
        )?.execute(params![encode_entity(cell, next), p.x, p.z, x, y, z, encode_entity(cell, old)])?
    };
    if changed != 1 {
        return Err(format!("方块实体 {cell:?} 与存档不一致，操作已取消").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
