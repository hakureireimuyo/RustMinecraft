//! Axis-aligned model coordinates in sixteenths of a block.
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl Bounds {
    pub const FULL: Self = Self::new([0; 3], [16; 3]);
    const fn new(min: [u8; 3], max: [u8; 3]) -> Self {
        let mut i = 0;
        while i < 3 {
            assert!(min[i] < max[i] && max[i] <= 16);
            i += 1;
        }
        Self { min, max }
    }

    pub fn min_vec3(self) -> Vec3 {
        Vec3::from_array(self.min.map(f32::from)) / 16.0
    }

    pub fn max_vec3(self) -> Vec3 {
        Vec3::from_array(self.max.map(f32::from)) / 16.0
    }

    pub fn overlaps(self, lo: Vec3, hi: Vec3) -> bool {
        let min = Vec3::from_array(self.min.map(f32::from));
        let max = Vec3::from_array(self.max.map(f32::from));
        (lo * 16.0).cmplt(max).all() && (hi * 16.0).cmpgt(min).all()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Empty,
    FullCube,
    Box(Bounds),
    Compound(Box<[Bounds]>),
}
impl Shape {
    pub fn boxes(&self) -> &[Bounds] {
        match self {
            Self::Empty => &[],
            Self::FullCube => &[Bounds::FULL],
            Self::Box(b) => std::slice::from_ref(b),
            Self::Compound(boxes) => boxes,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct MeshNode {
    pub name: String,
    pub pivot: Vec3,
    /// Shared across all placements, light settings and programmatic poses.
    pub triangles: std::ops::Range<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{
        FURNACE, Facing, GLASS, Geometry, MeshMaterial, OAK_LEAVES, STONE_SLAB, StateId, TORCH,
        info, mesh_library,
    };

    #[test]
    fn only_opaque_faces_cover_matching_rectangles() {
        let lower_slab = info(STONE_SLAB).model;
        let upper_slab = StateId::stone_slab(true).resolve().model;
        assert!(lower_slab.covers_face(1, false, Bounds::FULL));
        assert!(!lower_slab.covers_face(1, true, Bounds::FULL));
        assert!(upper_slab.covers_face(1, true, Bounds::FULL));
        let lower = lower_slab.selection().boxes()[0];
        for axis in [0, 2] {
            for positive in [false, true] {
                assert!(lower_slab.covers_face(axis, positive, lower));
                assert!(!lower_slab.covers_face(axis, positive, Bounds::FULL));
                assert!(!upper_slab.covers_face(axis, positive, lower));
                assert!(!info(GLASS).model.covers_face(axis, positive, lower));
                assert!(!info(OAK_LEAVES).model.covers_face(axis, positive, lower));
            }
        }
    }

    #[test]
    fn all_torch_states_share_one_material_and_one_connected_mesh() {
        let Geometry::Mesh(original) = &info(TORCH).model.geometry else {
            panic!()
        };
        assert_eq!(original.len(), 1);
        let library = mesh_library();
        let triangles = &library.triangles
            [original[0].triangles.start as usize..original[0].triangles.end as usize];
        assert!(
            triangles
                .iter()
                .all(|t| library.materials[t.material as usize] == MeshMaterial::named("torch"))
        );
        for state in StateId::all().filter(|s| s.block() == TORCH) {
            let model = state.resolve().model;
            let Geometry::Mesh(nodes) = &model.geometry else {
                panic!()
            };
            assert!(std::sync::Arc::ptr_eq(nodes, original));
            assert_eq!(model.collision, Shape::Empty);
            assert_eq!(model.selection().boxes().len(), 2);
            assert_eq!(model.active_lights().len(), usize::from(state.is_lit()));
            let [x, y, z] = state.support_offset().unwrap();
            let light = &model.lights[0];
            assert_eq!(light.node, Some(0));
            assert_eq!(&*light.name, "flame");
            let expected = Vec3::new(8. + x as f32 * 3., 12.5, 8. + z as f32 * 3.);
            assert!((light.position * 16. - expected).abs().max_element() < 1e-4);
            let support = Vec3::new(x as f32, y as f32, z as f32);
            let distance = triangles
                .iter()
                .flat_map(|t| t.corners)
                .map(|[a, b, c, ..]| {
                    let p = model.placement.point(Vec3::new(a, b, c));
                    0.5 - (p - Vec3::splat(0.5)).dot(support)
                })
                .fold(1., f32::min);
            assert!(distance.abs() < 1e-6, "{} {distance}", state.key());
        }
    }

    #[test]
    fn furnace_front_and_light_turn_together() {
        let base = StateId::default_for(FURNACE).unwrap();
        for (facing, expected) in
            Facing::ALL
                .into_iter()
                .zip([[0., -1.], [1., 0.], [0., 1.], [-1., 0.]])
        {
            let state = base.with_facing(facing).unwrap();
            assert_eq!(state.facing(), Some(facing));
            let model = state.resolve().model;
            assert_eq!(model.geometry, base.resolve().model.geometry);
            assert!(!model.covers_face(1, true, Bounds::FULL));
            let p = model.lights[0].position;
            assert!((p.x - 0.5 - expected[0] * 0.27).abs() < 1e-5);
            assert!((p.z - 0.5 - expected[1] * 0.27).abs() < 1e-5);
        }
    }
}
