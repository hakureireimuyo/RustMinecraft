use super::{MeshBuilder, SECTION_HEIGHT, Vertex, block};

impl MeshBuilder<'_> {
    pub(super) fn emit_models(&mut self) {
        for (cell @ [x, y, z], id) in std::mem::take(&mut self.special) {
            let exact = self.chunk.and_then(|c| {
                c.sections()
                    .voxel_state(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
            });
            // Surface columns have lost the distinction between root and reference.
            if exact.is_none() && block::info(id).model.cells != [1; 3] {
                continue;
            }
            let state = exact.unwrap_or_else(|| block::StateId::default_for(id).unwrap());
            let block::Geometry::Mesh(nodes) = &state.resolve().model.geometry else {
                continue;
            };
            let local = std::array::from_fn(|i| (self.base[i] + cell[i] as i32) as u16);
            for node in nodes.iter() {
                for triangle in node.triangles.clone() {
                    let start = self.data.vertices.len() as u32;
                    self.data.vertices.extend(
                        (0..3).map(|i| Vertex::model_corner(local, state, triangle * 3 + i)),
                    );
                    self.section_indices[y / SECTION_HEIGHT].extend(start..start + 3);
                    self.data.faces += 1;
                }
            }
        }
    }
}
