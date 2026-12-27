//! Axis-aligned model coordinates in sixteenths of a block.
use super::BlockId;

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

    pub fn overlaps(self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        (0..3).all(|i| lo[i] * 16.0 < self.max[i] as f32 && hi[i] * 16.0 > self.min[i] as f32)
    }
}

#[derive(Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub bounds: Bounds,
    pub material: BlockId,
    pub fallback_emissive: bool,
    /// Empty for the analytic cuboid path, otherwise indices into the shared mesh library.
    pub triangles: std::ops::Range<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{GLASS, GLOWSTONE, Geometry, OAK_LEAVES, STONE_SLAB, StateId, info};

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
    fn torch_head_selection_and_emitter_rotate_together() {
        for (mount, x, z) in [
            ("floor", 8, 8),
            ("north", 8, 5),
            ("east", 11, 8),
            ("south", 8, 11),
            ("west", 5, 8),
        ] {
            let key = format!("torch[lit=true,mount={mount}]");
            let model = StateId::from_key(&key).unwrap().resolve().model;
            let Geometry::Parts(parts) = &model.geometry else {
                panic!()
            };
            assert_eq!(model.collision, Shape::Empty);
            assert_eq!(model.lights.len(), 1);
            let off = StateId::from_key(&key.replace("true", "false"))
                .unwrap()
                .resolve()
                .model;
            assert!(off.lights.is_empty());
            assert_eq!(off.selection(), model.selection());
            assert_eq!(
                model.lights[0].position,
                [x as f32 / 16., 12.5 / 16., z as f32 / 16.]
            );
            let head = parts.iter().find(|p| p.material == GLOWSTONE).unwrap();
            assert!(model.selection().boxes().contains(&head.bounds));
            assert_eq!(model.lights[0].intensity, 0.93);
        }
    }
}
