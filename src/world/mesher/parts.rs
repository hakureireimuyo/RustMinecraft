use super::{Chunk, FACES, MeshBuilder, SECTION_HEIGHT, Vertex, block};

impl MeshBuilder {
    pub(super) fn emit_parts(&mut self, chunk: Option<&Chunk>) {
        for ([x, y, z], id) in std::mem::take(&mut self.special) {
            let model = chunk
                .and_then(|c| {
                    c.sections()
                        .voxel_state(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
                })
                .map_or_else(|| block::info(id).model, |s| s.resolve().model);
            let block::Geometry::Parts(parts) = model.geometry else {
                continue;
            };
            let cell = [x, y, z];
            for part in parts {
                for (face_index, face) in FACES.iter().enumerate() {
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
                        vertex.set_fraction(offset);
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
