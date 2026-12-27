//! Resolve gameplay placement once. Vertex data and the authored control names stay shared.
use super::*;

impl Definition {
    pub(super) fn resolve(&self, state: StateId, meshes: &MeshLibrary) -> Result<Model, String> {
        let mut model = self.base.clone();
        model.powered = !matches!(state.block(), TORCH | GLOWSTONE) || state.is_lit();
        model.support_offset = policy(state).2;
        let pose = match (state.block(), model.support_offset) {
            (STONE_SLAB, _) if state == StateId::stone_slab(true) => self.alternate,
            (TORCH, Some([x, 0, z])) => self.alternate.facing(Facing::toward(x as f32, z as f32)),
            _ => Placement::default().facing(state.facing().unwrap_or(Facing::North)),
        };
        model.placement = pose;
        if let Geometry::Mesh(nodes) = &model.geometry {
            for node in nodes.iter() {
                for i in node.triangles.clone() {
                    for [x, y, z, ..] in meshes.triangles[i as usize].corners {
                        checked(pose.point([x, y, z]))?;
                    }
                }
            }
            if let [node] = &**nodes {
                model.solid_box = solid_box(node, meshes, pose);
            }
        }
        if pose != Placement::default() {
            model.collision = transform_shape(&model.collision, pose)?;
            model.selection = model
                .selection
                .as_ref()
                .map(|s| transform_shape(s, pose))
                .transpose()?;
            for light in &mut model.lights {
                light.position = checked(pose.point(light.position))?;
            }
        }
        Ok(model)
    }
}

fn checked(p: [f32; 3]) -> Result<[f32; 3], String> {
    if p.iter().all(|n| (-1e-6..=1.000001).contains(n)) {
        Ok(p.map(|n| n.clamp(0., 1.)))
    } else {
        Err("放置后的网格、框或点光源超出占格".into())
    }
}

fn transform_shape(shape: &Shape, pose: Placement) -> Result<Shape, String> {
    let mut boxes = Vec::new();
    for b in shape.boxes() {
        let mut lo = [16; 3];
        let mut hi = [0; 3];
        for bits in 0..8 {
            let p = std::array::from_fn(|i| {
                let v = if bits & (1 << i) == 0 {
                    b.min[i]
                } else {
                    b.max[i]
                };
                v as f32 / 16.
            });
            for (axis, v) in checked(pose.point(p))?.into_iter().enumerate() {
                lo[axis] = lo[axis].min((v * 16. + 1e-5).floor() as u8);
                hi[axis] = hi[axis].max((v * 16. - 1e-5).ceil() as u8);
            }
        }
        boxes.push(Bounds { min: lo, max: hi });
    }
    Ok(match boxes.as_slice() {
        [] => Shape::Empty,
        [Bounds::FULL] => Shape::FullCube,
        [b] => Shape::Box(*b),
        _ => Shape::Compound(boxes.into()),
    })
}

// Occlusion is conservative. Only two complementary triangles per side of a closed
// grid-aligned box qualify. Its material and UVs still take the ordinary mesh path.
fn solid_box(node: &MeshNode, meshes: &MeshLibrary, pose: Placement) -> Option<Bounds> {
    if node.triangles.len() != 12 {
        return None;
    }
    let mut b = Bounds {
        min: [16; 3],
        max: [0; 3],
    };
    let mut points = [[[0u8; 3]; 3]; 12];
    for (tri, i) in points.iter_mut().zip(node.triangles.clone()) {
        for (p, [x, y, z, ..]) in tri.iter_mut().zip(meshes.triangles[i as usize].corners) {
            for (axis, coord) in pose.point([x, y, z]).into_iter().enumerate() {
                let v = coord * 16.;
                if v.round() != v {
                    return None;
                }
                p[axis] = v as u8;
                b.min[axis] = b.min[axis].min(p[axis]);
                b.max[axis] = b.max[axis].max(p[axis]);
            }
        }
    }
    if (0..3).any(|i| b.min[i] >= b.max[i]) {
        return None;
    }
    let mut sides = [0u8; 6];
    for tri in points {
        let i = (0..3).find(|&i| tri.iter().all(|p| p[i] == tri[0][i]))?;
        let (u, v) = ((i + 1) % 3, (i + 2) % 3);
        let mut mask = 0u8;
        for p in tri {
            if (0..3).any(|j| p[j] != b.min[j] && p[j] != b.max[j]) {
                return None;
            }
            mask |= 1 << (u8::from(p[u] == b.max[u]) + 2 * u8::from(p[v] == b.max[v]));
        }
        if mask.count_ones() != 3 {
            return None;
        }
        let side = &mut sides[2 * i + usize::from(tri[0][i] == b.max[i])];
        if *side == 0 {
            *side = mask;
        } else if *side != 15 && matches!(*side & mask, 0b1001 | 0b0110) {
            *side = 15;
        } else {
            return None;
        }
    }
    (sides == [15; 6]).then_some(b)
}
