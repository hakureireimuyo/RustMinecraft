//! Validate references in the same storage snapshot, without activating neighbouring chunks.
use super::{
    ChunkPos, Connection, Header, Result, VOXEL_SECTION_SIZE as SIDE, Voxels, checksum, meta,
    params, section,
};
use crate::world::block::StateId;
use mc_voxel::CubeBlocks;
use std::collections::HashMap;

pub(super) fn verify(db: &Connection, h: &Header, chunk: &Voxels, layers: &[usize]) -> Result<()> {
    let (ox, oz) = chunk.pos.origin();
    let mut neighbors = HashMap::new();
    let mut read = |cell: [i32; 3], delta: [i32; 3]| -> Result<StateId> {
        let add = |i: usize| cell[i].checked_add(delta[i]).ok_or("多格对象越界");
        let [x, y, z] = [add(0)?, add(1)?, add(2)?];
        let p = ChunkPos::from_block(x, z);
        if p == chunk.pos {
            return chunk.state([x, y, z]);
        }
        // Read only the referenced section. Never recurse into another chunk's references.
        let y = usize::try_from(y)?;
        let sy = y / SIDE;
        let key = (p, sy);
        if let std::collections::hash_map::Entry::Vacant(entry) = neighbors.entry(key) {
            if sy >= h.definition.layers()
                || !meta(db, h, p)?.is_some_and(|(_, mask)| mask & (1 << sy) != 0)
            {
                return Err(format!("多格对象 {cell:?} 引用的相邻体素段缺失").into());
            }
            let mut stmt = db.prepare_cached(
                "SELECT payload,checksum FROM sections WHERE cx=? AND cz=? AND sy=?",
            )?;
            let mut rows = stmt.query(params![p.x, p.z, sy])?;
            let row = rows.next()?.ok_or("多格对象引用的相邻体素段缺失")?;
            let bytes = row.get_ref(0)?.as_blob()?;
            if checksum(p, sy, bytes) != row.get::<_, u32>(1)? {
                return Err("多格对象引用的相邻体素段校验失败".into());
            }
            entry.insert(section::decode(bytes)?);
        }
        Ok(neighbors[&key].state(SIDE, [ChunkPos::local_x(x), y % SIDE, ChunkPos::local_z(z)])?)
    };
    for &sy in layers {
        let CubeBlocks::Dense(data) = &chunk.cubes[&sy] else {
            return Err("多格对象不能以相同根或成员填满整段".into());
        };
        for (index, &state) in data.iter().enumerate() {
            let cell = [
                ox + (index % SIDE) as i32,
                (sy * SIDE + index / (SIDE * SIDE)) as i32,
                oz + (index / SIDE % SIDE) as i32,
            ];
            if let Some(delta) = state.member_offset() {
                let owner = read(cell, delta.map(|v| -v))?;
                if !owner.members().contains(&(delta, state)) {
                    return Err(format!("多格对象成员 {cell:?} 找不到匹配的根").into());
                }
            }
            for &(delta, member) in state.members() {
                if read(cell, delta)? != member {
                    return Err(format!("多格对象根 {cell:?} 缺少成员 {delta:?}").into());
                }
            }
        }
    }
    Ok(())
}
