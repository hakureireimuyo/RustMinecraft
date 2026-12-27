//! Resolve gameplay placement once. Vertex data and the authored control names stay shared.
use super::*;
use glam::Vec3;

impl Definition {
    pub(super) fn resolve(&self, state: StateId, meshes: &MeshLibrary) -> Result<Model, String> {
        let mut model = self.base.clone();
        model.powered = state.lit().unwrap_or(state.definition().entity.is_none());
        let pose = match state.properties() {
            Properties::Slab { upper: true, .. } => self.alternate,
            Properties::Mounted {
                mount: Mount::Wall(side),
                ..
            } => self.alternate.facing(side, model.cells),
            Properties::Facing(side) => Placement::default().facing(side, model.cells),
            Properties::Hinged { facing, open } => {
                let Geometry::Mesh(nodes) = &model.geometry else {
                    return Err("铰链模型需要网格".into());
                };
                let panel = nodes
                    .iter()
                    .find(|n| n.name == "panel")
                    .ok_or("请将门板节点命名为 panel，物体原点放在铰链轴上")?;
                let swing = if open {
                    Placement::hinged(panel.pivot)
                } else {
                    Placement::default()
                };
                swing.facing(facing, model.cells)
            }
            _ => Placement::default(),
        };
        model.placement = pose;
        if matches!(state.facing(), Some(Facing::East | Facing::West)) {
            model.cells.swap(0, 2);
        }
        let [width, height, depth] = model.cells;
        let mut members = Vec::new();
        for y in 0..height {
            for z in 0..depth {
                for x in 0..width {
                    let delta = [x, y, z];
                    if delta != [0; 3] {
                        let key = state
                            .with_properties(Properties::Member(delta))
                            .ok_or_else(|| format!("占格偏移 {delta:?} 未注册"))?;
                        members.push((delta.map(i32::from), key));
                    }
                }
            }
        }
        model.members = members.into();
        if let Geometry::Mesh(nodes) = &model.geometry {
            for node in nodes.iter() {
                for i in node.triangles.clone() {
                    for [x, y, z, ..] in meshes.triangles[i as usize].corners {
                        checked(pose.point(Vec3::new(x, y, z)), model.cells)?;
                    }
                }
            }
            if model.members.is_empty()
                && let [node] = &**nodes
            {
                model.solid_box = solid_box(node, meshes, pose);
            }
        }
        if pose != Placement::default() {
            model.collision = transform_shape(&model.collision, pose, model.cells)?;
            model.selection = model
                .selection
                .as_ref()
                .map(|s| transform_shape(s, pose, model.cells))
                .transpose()?;
            for light in &mut model.lights {
                light.position = checked(pose.point(light.position), model.cells)?;
            }
        }
        Ok(model)
    }
}

fn checked(p: Vec3, cells: [u8; 3]) -> Result<Vec3, String> {
    let max = Vec3::from_array(cells.map(f32::from));
    if p.cmpge(Vec3::splat(-1e-6)).all() && p.cmple(max + 1e-6).all() {
        Ok(p.clamp(Vec3::ZERO, max))
    } else {
        Err("放置后的网格、框或点光源超出占格".into())
    }
}

fn transform_shape(shape: &Shape, pose: Placement, cells: [u8; 3]) -> Result<Shape, String> {
    let mut boxes = Vec::new();
    for b in shape.boxes() {
        let (min, max) = (b.min_vec3(), b.max_vec3());
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for bits in 0..8 {
            let corner = Vec3::new(
                if bits & 1 == 0 { min.x } else { max.x },
                if bits & 2 == 0 { min.y } else { max.y },
                if bits & 4 == 0 { min.z } else { max.z },
            );
            let p = checked(pose.point(corner), cells)?;
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let min = (lo * 16. + 1e-5).floor().as_uvec3();
        let max = (hi * 16. - 1e-5).ceil().as_uvec3();
        boxes.push(Bounds {
            min: min.to_array().map(|v| v as u8),
            max: max.to_array().map(|v| v as u8),
        });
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
            let grid = pose.point(Vec3::new(x, y, z)) * 16.;
            if (grid - grid.round()).abs().max_element() > 1e-5 {
                return None;
            }
            for (axis, v) in grid.round().to_array().into_iter().enumerate() {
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
