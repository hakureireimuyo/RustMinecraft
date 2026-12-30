//! One complete non-air 16³ section. Palette slots are assigned in voxel order.
use super::Result;
use crate::world::{
    binary::{Reader, Writer},
    block::StateId,
    coords::VOXEL_SECTION_SIZE as SIDE,
};
use mc_voxel::CubeBlocks;
use std::collections::BTreeMap;

const COUNT: usize = SIDE * SIDE * SIDE;
fn width(n: usize) -> usize {
    (usize::BITS - (n - 1).leading_zeros()) as usize
}

pub(super) fn encode(cube: &CubeBlocks) -> Result<Option<Vec<u8>>> {
    cube.validate(SIDE)?;
    let ids = match cube {
        CubeBlocks::Uniform(id) => std::slice::from_ref(id),
        CubeBlocks::Dense(data) => data.as_ref(),
    };
    let mut slots = BTreeMap::new();
    let mut names = Vec::new();
    for &id in ids {
        if let std::collections::btree_map::Entry::Vacant(entry) = slots.entry(id) {
            let name = id.key();
            entry.insert(names.len());
            names.push(name);
        }
    }
    if names.len() == 1 && ids[0] == StateId::AIR {
        return Ok(None);
    }
    let bits = width(names.len());
    let mut w = Writer::new(32 + bits * COUNT / 8);
    w.bytes(b"MCVS");
    w.u8(2);
    w.u8(bits as u8);
    w.u16(names.len() as u16);
    for name in names {
        w.u8(name.len().try_into()?);
        w.bytes(name.as_bytes());
    }
    if bits != 0 {
        let (mut buf, mut used) = (0usize, 0);
        for id in ids {
            buf |= slots[id] << used;
            used += bits;
            while used >= 8 {
                w.u8(buf as u8);
                buf >>= 8;
                used -= 8;
            }
        }
        debug_assert_eq!(used, 0);
    }
    Ok(Some(w.finish()))
}

pub(super) fn decode(data: &[u8]) -> Result<CubeBlocks> {
    decode_with_ownership(data).map(|(cube, _)| cube)
}

/// Only sections with multi-cell entries need a second pass over the decoded voxels.
pub(super) fn decode_with_ownership(data: &[u8]) -> Result<(CubeBlocks, bool)> {
    let mut r = Reader::new(data);
    if r.take(4)? != b"MCVS" || r.u8()? != 2 {
        return Err("未知体素段格式".into());
    }
    let bits = r.u8()? as usize;
    let n = r.u16()? as usize;
    if n == 0 || n > COUNT || n > StateId::COUNT || width(n) != bits {
        return Err("体素段调色板大小或位宽非法".into());
    }
    let mut palette = Vec::with_capacity(n);
    for _ in 0..n {
        let len = r.u8()? as usize;
        let name = std::str::from_utf8(r.take(len)?)?;
        let id = StateId::from_key(name).ok_or_else(|| format!("未知方块状态 {name}"))?;
        if palette.contains(&id) {
            return Err("重复方块状态".into());
        }
        palette.push(id);
    }
    let multi = palette
        .iter()
        .any(|id| id.member_offset().is_some() || !id.members().is_empty());
    if n == 1 {
        r.finish()?;
        if palette[0] == StateId::AIR {
            return Err("空气段不应存在独立记录".into());
        }
        return Ok((CubeBlocks::Uniform(palette[0]), multi));
    }
    let mut voxels = Vec::with_capacity(COUNT);
    let (mut buf, mut used, mut seen) = (0usize, 0, 0);
    for _ in 0..COUNT {
        while used < bits {
            buf |= (r.u8()? as usize) << used;
            used += 8;
        }
        let slot = buf & ((1 << bits) - 1);
        buf >>= bits;
        used -= bits;
        if slot > seen || slot >= n {
            return Err("非法体素调色板索引".into());
        }
        if slot == seen {
            seen += 1;
        }
        voxels.push(palette[slot]);
    }
    r.finish()?;
    if seen != n {
        return Err("体素调色板含未使用的方块".into());
    }
    Ok((CubeBlocks::dense(SIDE, voxels.into_boxed_slice())?, multi))
}
