//! One lossless leaf serves both the streaming window and the first mesh level.
use super::{
    Faces, LAYERS, N, Patch, Reader, Result, SolidSpan, Surface, SurfaceChunk, Writer, block,
};
use crate::world::ColumnStep;

struct Rect {
    x: u8,
    z: u8,
    end_x: u8,
    end_z: u8,
    column: Vec<SolidSpan>,
}

pub(super) struct Leaf {
    rects: Vec<Rect>,
    owners: [u16; N * N],
}

impl Leaf {
    fn empty() -> Self {
        Self {
            rects: Vec::new(),
            owners: [u16::MAX; N * N],
        }
    }

    fn push(&mut self, rect: Rect) -> Result<()> {
        if rect.x >= rect.end_x
            || rect.z >= rect.end_z
            || rect.end_x as usize > N
            || rect.end_z as usize > N
        {
            return Err("叶节点矩形越界".into());
        }
        for z in rect.z..rect.end_z {
            for x in rect.x..rect.end_x {
                let owner = &mut self.owners[z as usize * N + x as usize];
                if *owner != u16::MAX {
                    return Err("叶节点矩形重叠".into());
                }
                *owner = self.rects.len() as u16;
            }
        }
        self.rects.push(rect);
        Ok(())
    }

    pub(super) fn from_surface(surface: &SurfaceChunk) -> Result<Self> {
        if surface.step() != ColumnStep::Exact {
            return Err("叶节点需要精确地表".into());
        }
        let mut leaf = Self::empty();
        for z in 0..N {
            for x in 0..N {
                if leaf.owners[z * N + x] != u16::MAX {
                    continue;
                }
                let column = surface.column(x, z);
                let matches = |a: usize, b: usize| {
                    leaf.owners[b * N + a] == u16::MAX && surface.column(a, b) == column
                };
                let mut end_x = x + 1;
                while end_x < N && matches(end_x, z) {
                    end_x += 1;
                }
                let mut end_z = z + 1;
                while end_z < N && (x..end_x).all(|a| matches(a, end_z)) {
                    end_z += 1;
                }
                leaf.push(Rect {
                    x: x as u8,
                    z: z as u8,
                    end_x: end_x as u8,
                    end_z: end_z as u8,
                    column: column.to_vec(),
                })?;
            }
        }
        Ok(leaf)
    }

    pub(super) fn sample(&self, step: ColumnStep) -> SurfaceChunk {
        let mut page = SurfaceChunk::at_step(step);
        for z in (0..N).step_by(step as usize) {
            for x in (0..N).step_by(step as usize) {
                page.push_column(&self.rects[self.owners[z * N + x] as usize].column);
            }
        }
        page
    }

    pub(super) fn mesh(&self) -> Vec<Patch> {
        let mut out = Vec::new();
        for rect in &self.rects {
            let start = out.len();
            let mut spans = rect.column.iter().rev().peekable();
            // Walk down from the roof. Material changes inside a solid are not faces.
            while let Some(top) = spans.next() {
                let mut bottom = top;
                while let Some(next) = spans.next_if(|s| s.end == bottom.start) {
                    bottom = next;
                }
                out.push(Patch {
                    x: rect.x,
                    z: rect.z,
                    end_x: rect.end_x,
                    end_z: rect.end_z,
                    faces: Faces {
                        lo: bottom.start,
                        hi: top.end,
                        top: top.material(top.end - 1),
                        bottom: bottom.material(bottom.start),
                    },
                });
                if out.len() - start == LAYERS {
                    break;
                }
            }
            out[start..].reverse();
        }
        out
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new(512);
        w.bytes(b"MLLF");
        w.u16(1);
        w.u16(self.rects.len().try_into()?);
        for rect in &self.rects {
            w.bytes(&[rect.x, rect.z, rect.end_x, rect.end_z]);
            w.u16(rect.column.len().try_into()?);
            for span in &rect.column {
                w.u16(span.start);
                w.u16(span.end);
                let name = block::info(span.base).name.as_bytes();
                w.u8(name.len().try_into()?);
                w.bytes(name);
                w.u8(span.surface as u8);
            }
        }
        Ok(w.finish())
    }

    pub(super) fn decode(data: &[u8], height: usize) -> Result<Self> {
        let mut r = Reader::new(data);
        if r.take(4)? != b"MLLF" || r.u16()? != 1 {
            return Err("未知叶节点格式".into());
        }
        let mut leaf = Self::empty();
        let count = r.u16()? as usize;
        if count > N * N {
            return Err("叶节点矩形过多".into());
        }
        for _ in 0..count {
            let (x, z, end_x, end_z) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
            let len = r.u16()? as usize;
            if len > height {
                return Err("叶节点区间过多".into());
            }
            let mut column = Vec::with_capacity(len);
            let mut last = 0;
            for _ in 0..len {
                let (start, end) = (r.u16()?, r.u16()?);
                if start < last || start >= end || end as usize > height {
                    return Err("叶节点区间非法".into());
                }
                last = end;
                let n = r.u8()? as usize;
                let base = block::id_named(std::str::from_utf8(r.take(n)?)?)
                    .filter(|&id| id != block::AIR)
                    .ok_or("未知叶节点材质")?;
                let surface = Surface::from_u8(r.u8()?).ok_or("未知覆盖材质")?;
                column.push(SolidSpan {
                    start,
                    end,
                    base,
                    surface,
                });
            }
            leaf.push(Rect {
                x,
                z,
                end_x,
                end_z,
                column,
            })?;
        }
        r.finish()?;
        if leaf.owners.contains(&u16::MAX) {
            return Err("叶节点覆盖不完整".into());
        }
        Ok(leaf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_columns_survive_mesh_layer_limits_and_material_boundaries() -> Result<()> {
        let mut page = SurfaceChunk::new();
        let span = |start, end, base| SolidSpan {
            start,
            end,
            base,
            surface: Surface::Bare,
        };
        let mut column: Vec<_> = (0..6)
            .map(|i| span(3 * i, 3 * i + 1, block::STONE))
            .collect();
        column.push(span(16, 17, block::GLOWSTONE));
        column.push(SolidSpan {
            surface: Surface::Grass,
            ..span(17, 23, block::STONE)
        });
        for _ in 0..N * N {
            page.push_column(&column);
        }
        let bytes = Leaf::from_surface(&page)?.encode()?;
        let leaf = Leaf::decode(&bytes, 32)?;
        assert_eq!(leaf.rects.len(), 1);
        let mesh = leaf.mesh();
        assert_eq!(mesh.len(), LAYERS);
        assert_eq!(
            mesh.last().unwrap().planes(),
            (15, 23, block::GRASS, block::STONE)
        );
        for step in [
            ColumnStep::Exact,
            ColumnStep::Two,
            ColumnStep::Four,
            ColumnStep::Eight,
        ] {
            let near = leaf.sample(step);
            assert_eq!(near.column(15, 15), column);
            assert_eq!(near.get(0, 0, 0), block::STONE);
            assert_eq!(near.get(0, 1, 0), block::AIR);
            assert_eq!(near.get(0, 16, 0), block::GLOWSTONE);
            assert_eq!(near.get(0, 22, 0), block::GRASS);
        }
        for i in 0..bytes.len() {
            assert!(Leaf::decode(&bytes[..i], 32).is_err());
        }
        assert!(Leaf::decode(&bytes, 22).is_err());
        let mut missing = bytes.clone();
        missing[10] = 15;
        assert!(Leaf::decode(&missing, 32).is_err());
        let mut overlap = bytes.clone();
        overlap[6] = 2;
        overlap.extend_from_slice(&bytes[8..]);
        assert!(Leaf::decode(&overlap, 32).is_err());
        Ok(())
    }
}
