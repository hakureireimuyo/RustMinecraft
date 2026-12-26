use crate::world::{
    block::{self, BlockId},
    chunk::Chunk,
    mesher,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Quad {
    pub face: u8,
    pub id: BlockId,
    pub lo: [u16; 3],
    pub hi: [u16; 3],
}
pub(super) type Mesh = Vec<Quad>;

pub(super) fn extract(chunk: &Chunk, height: usize) -> Mesh {
    let mesh = mesher::isolated_mesh(chunk, height);
    mesh.vertices
        .chunks_exact(4)
        .map(|vertices| {
            let packed = vertices[0].packed;
            let a = vertices[0].pos;
            let b = vertices[2].pos;
            Quad {
                face: (packed & 7) as u8,
                id: (packed >> 8) as u16,
                lo: std::array::from_fn(|i| a[i].min(b[i])),
                hi: std::array::from_fn(|i| a[i].max(b[i])),
            }
        })
        .collect()
}

// Opposing walls can have different rectangle splits. Intersect vertical runs
// on the shared plane only, without expanding either child to a voxel grid.
fn visible(out: &mut Mesh, walls: &[Quad], opposite: &[Quad]) {
    let mut start = 0;
    for &wall in walls {
        let mut rest = wall;
        while start < opposite.len() && opposite[start].hi[1] <= wall.lo[1] {
            start += 1;
        }
        for other in &opposite[start..] {
            if other.lo[1] >= wall.hi[1] {
                break;
            }
            if other.id != wall.id && !block::info(other.id).is_opaque {
                continue;
            }
            if rest.lo[1] < other.lo[1] {
                let mut piece = rest;
                piece.hi[1] = other.lo[1];
                out.push(piece);
            }
            rest.lo[1] = rest.lo[1].max(other.hi[1]);
        }
        if rest.lo[1] < rest.hi[1] {
            out.push(rest);
        }
    }
}

fn merge(mesh: &mut Mesh, axis: usize) {
    let key = |q: &Quad| {
        let mut lo = q.lo;
        let mut hi = q.hi;
        lo[axis] = 0;
        hi[axis] = 0;
        (q.face, q.id, lo, hi)
    };
    mesh.sort_unstable_by_key(|q| (key(q), q.lo[axis]));
    mesh.dedup_by(|next, prev| {
        if next.face as usize / 2 != axis
            && key(next) == key(prev)
            && prev.hi[axis] == next.lo[axis]
        {
            prev.hi[axis] = next.hi[axis];
            true
        } else {
            false
        }
    });
}

pub(super) fn combine(half: u16, children: Vec<([u16; 3], Mesh)>) -> Mesh {
    let mut result = vec![];
    let mut seams = BTreeMap::<(usize, u16), [Mesh; 2]>::new();
    for (offset, child) in children {
        for mut q in child {
            for (i, d) in offset.into_iter().enumerate() {
                q.lo[i] += d;
                q.hi[i] += d;
            }
            let normal = usize::from(q.face / 2);
            if normal == 1 || q.lo[normal] != half {
                result.push(q);
                continue;
            }
            let u = 2 - normal;
            for x in q.lo[u]..q.hi[u] {
                q.lo[u] = x;
                q.hi[u] = x + 1;
                seams.entry((normal, x)).or_default()[usize::from(q.face % 2)].push(q);
            }
        }
    }
    for [mut a, mut b] in seams.into_values() {
        a.sort_unstable_by_key(|q| q.lo[1]);
        b.sort_unstable_by_key(|q| q.lo[1]);
        visible(&mut result, &a, &b);
        visible(&mut result, &b, &a);
    }
    for axis in [1, 0, 2] {
        merge(&mut result, axis);
    }
    result
}
