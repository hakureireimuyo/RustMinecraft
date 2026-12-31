//! 将段索引按不透明、半透明和水面分组。
use crate::Vertex;
use content::block::{self, Geometry};

// Keep opaque indices first, followed by PBR translucent blocks (so shadow draws cover
// `0..opaque_count + translucent_count` in one range), and procedural water last.
pub fn split_transparent(
    vertices: &[Vertex],
    indices: &mut Vec<u32>,
    translucent: &mut Vec<u32>,
    water: &mut Vec<u32>,
) {
    let mut write = 0;
    for start in (0..indices.len()).step_by(3) {
        let vertex = vertices[indices[start] as usize];
        // UV meshes always use the opaque/cutout pass. Their ID field is a state slot.
        if !vertex.is_model_corner() {
            let block_id = (vertex.packed >> Vertex::BLOCK_SHIFT) as u16;
            let model = block::info(block_id).model;
            match &model.geometry {
                Geometry::Fluid => {
                    water.extend_from_slice(&indices[start..start + 3]);
                    continue;
                }
                Geometry::Cube if model.uses_translucent_pass() => {
                    translucent.extend_from_slice(&indices[start..start + 3]);
                    continue;
                }
                Geometry::Invisible | Geometry::PlantInstance => continue,
                Geometry::Cube | Geometry::Mesh(_) => {}
            }
        }
        if write != start {
            indices.copy_within(start..start + 3, write);
        }
        write += 3;
    }
    indices.truncate(write);
}

/// 每个通道占一条连续索引带。宿主从分组前的格号或原始索引取得段号、包围盒等信息。
pub struct Part<T> {
    pub owner: T,
    pub passes: [std::ops::Range<u32>; 3],
}

pub struct Packed<T> {
    pub indices: Vec<u32>,
    pub parts: Vec<Part<T>>,
    pub opaque_count: u32,
    pub translucent_count: u32,
}

pub fn pack_cells<T>(
    vertices: &[Vertex],
    cells: Vec<Vec<u32>>,
    mut owner: impl FnMut(usize, &[u32]) -> T,
) -> Packed<T> {
    let mut indices = Vec::with_capacity(cells.iter().map(Vec::len).sum());
    let mut parts = Vec::new();
    let mut translucent = Vec::new();
    let mut water = Vec::new();
    for (index, mut cell) in cells.into_iter().enumerate() {
        if cell.is_empty() {
            continue;
        }
        let key = owner(index, &cell);
        let start = indices.len() as u32;
        let glass_start = translucent.len() as u32;
        let water_start = water.len() as u32;
        split_transparent(vertices, &mut cell, &mut translucent, &mut water);
        indices.append(&mut cell);
        parts.push(Part {
            owner: key,
            passes: [
                start..indices.len() as u32,
                glass_start..translucent.len() as u32,
                water_start..water.len() as u32,
            ],
        });
    }
    let opaque_count = indices.len() as u32;
    let translucent_count = translucent.len() as u32;
    for part in &mut parts {
        let [_, glass, water] = &mut part.passes;
        *glass = glass.start + opaque_count..glass.end + opaque_count;
        let offset = opaque_count + translucent_count;
        *water = water.start + offset..water.end + offset;
    }
    indices.append(&mut translucent);
    indices.append(&mut water);
    Packed {
        indices,
        parts,
        opaque_count,
        translucent_count,
    }
}
