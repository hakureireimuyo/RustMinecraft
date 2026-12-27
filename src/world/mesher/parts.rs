use super::{Chunk, FACES, MeshBuilder, SECTION_HEIGHT, Vertex, block};

fn covered(chunk: &Chunk, cell: [usize; 3], face: &super::Face, bounds: block::Bounds) -> bool {
    let axis = face.normal_axis;
    let positive = face.dir[axis] > 0;
    if (positive && bounds.max[axis] != 16) || (!positive && bounds.min[axis] != 0) {
        return false;
    }
    let mut other = cell;
    let Some(n) = other[axis].checked_add_signed(face.dir[axis] as isize) else {
        return false;
    };
    other[axis] = n;
    let [x, y, z] = other;
    let sections = chunk.sections();
    // Neighbour snapshots only carry surface IDs, not the orientation of a slab.
    x < sections.side()
        && z < sections.side()
        && sections
            .voxel_state(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
            .is_some_and(|state| state.resolve().model.covers_face(axis, !positive, bounds))
}

impl MeshBuilder {
    pub(super) fn emit_parts(&mut self, chunk: Option<&Chunk>, exact: bool) {
        for ([x, y, z], id) in std::mem::take(&mut self.special) {
            let model = chunk
                .and_then(|c| {
                    c.sections()
                        .voxel_state(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
                })
                .map_or_else(|| block::info(id).model, |s| s.resolve().model);
            let block::Geometry::Parts(parts) = &model.geometry else {
                continue;
            };
            let cell = [x, y, z];
            for part in parts {
                if !part.triangles.is_empty() {
                    let local = std::array::from_fn(|i| (self.base[i] + cell[i] as i32) as u16);
                    for triangle in part.triangles.clone() {
                        for corner in 0..3 {
                            let index = self.data.vertices.len() as u32;
                            self.data.vertices.push(Vertex::model_corner(
                                local,
                                part.material,
                                triangle * 3 + corner,
                                part.fallback_emissive,
                            ));
                            self.section_indices[y / SECTION_HEIGHT].push(index);
                        }
                        self.data.faces += 1;
                    }
                    continue;
                }
                for (face_index, face) in FACES.iter().enumerate() {
                    if exact && chunk.is_some_and(|c| covered(c, cell, face, part.bounds)) {
                        continue;
                    }
                    let start = self.data.vertices.len() as u32;
                    for corner in face.corners {
                        let mut offset = [0; 3];
                        let local = std::array::from_fn(|i| {
                            let value = if corner[i] == 0 {
                                part.bounds.min[i]
                            } else {
                                part.bounds.max[i]
                            };
                            offset[i] = value % 16;
                            (self.base[i] + cell[i] as i32 + i32::from(value / 16)) as u16
                        });
                        let mut vertex = Vertex::new(local, face_index as u32, 4, part.material, 1);
                        vertex.set_fraction(offset, part.fallback_emissive);
                        self.data.vertices.push(vertex);
                    }
                    self.section_indices[y / SECTION_HEIGHT]
                        .extend([0, 1, 2, 0, 2, 3].map(|i| start + i));
                    self.data.quads += 1;
                    self.data.faces += 1;
                }
            }
        }
    }
}
