//! Axis-aligned model coordinates in sixteenths of a block.
use super::{ASH, BlockId, GLOWSTONE, JUNGLE_LOG, STONE, model::*};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Empty,
    FullCube,
    Box(Bounds),
    Compound(&'static [Bounds]),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub bounds: Bounds,
    pub material: BlockId,
    pub fallback_emissive: bool,
}

pub(super) const SLAB: Model = slab(&[Part {
    bounds: Bounds::new([0; 3], [16, 8, 16]),
    material: STONE,
    fallback_emissive: false,
}]);
pub(super) const UPPER_SLAB: Model = slab(&[Part {
    bounds: Bounds::new([0, 8, 0], [16; 3]),
    material: STONE,
    fallback_emissive: false,
}]);

const fn slab(parts: &'static [Part; 1]) -> Model {
    Model {
        geometry: Geometry::Parts(parts),
        collision: Shape::Box(parts[0].bounds),
        selection: Shape::Box(parts[0].bounds),
        ..CUBE
    }
}

// Rotate the north-wall fixture around the centre of the cell before registration.
const fn rotate(mut b: Bounds, turns: u8) -> Bounds {
    let mut n = 0;
    while n < turns {
        b = Bounds::new(
            [16 - b.max[2], b.min[1], b.min[0]],
            [16 - b.min[2], b.max[1], b.max[0]],
        );
        n += 1;
    }
    b
}
const fn flame(head: Bounds) -> PointLight {
    const fn mid(head: Bounds, i: usize) -> f32 {
        (head.min[i] + head.max[i]) as f32 / 32.
    }
    PointLight {
        position: [mid(head, 0), mid(head, 1), mid(head, 2)],
        linear_rgb: [1., 0.52, 0.18],
        intensity: 0.93,
        source_radius: 0.1,
        range: 14.,
        casts_shadows: false,
    }
}

const FIXTURE: Model = Model {
    collision: Shape::Empty,
    selection: Shape::Empty,
    medium: Medium::Clear,
    ..CUBE
};

// A fixture shares its transformed boxes across its lit and cold variants.
macro_rules! fixture {
    ($lit:ident, $cold:ident, $support:expr, $stem:expr, $head:expr $(, $arm:expr)?) => {
        pub(super) const $lit: Model = Model {
            geometry: Geometry::Parts(&[
                Part { bounds: $stem, material: JUNGLE_LOG, fallback_emissive: false },
                Part { bounds: $head, material: GLOWSTONE, fallback_emissive: true },
                $(Part { bounds: $arm, material: JUNGLE_LOG, fallback_emissive: false },)?
            ]),
            selection: Shape::Compound(&[$stem, $head, $($arm,)?]),
            support_offset: Some($support),
            lights: &[flame($head)],
            ..FIXTURE
        };
        pub(super) const $cold: Model = Model {
            geometry: Geometry::Parts(&[
                Part { bounds: $stem, material: JUNGLE_LOG, fallback_emissive: false },
                Part { bounds: $head, material: ASH, fallback_emissive: false },
                $(Part { bounds: $arm, material: JUNGLE_LOG, fallback_emissive: false },)?
            ]),
            selection: $lit.selection,
            support_offset: $lit.support_offset,
            ..FIXTURE
        };
    };
}
fixture!(
    TORCH,
    COLD,
    [0, -1, 0],
    Bounds::new([7, 0, 7], [9, 11, 9]),
    Bounds::new([6, 11, 6], [10, 14, 10])
);
macro_rules! wall {
    ($lit:ident, $cold:ident, $turns:expr) => {
        fixture!(
            $lit,
            $cold,
            [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]][$turns],
            rotate(Bounds::new([7, 4, 4], [9, 11, 6]), $turns),
            rotate(Bounds::new([6, 11, 3], [10, 14, 7]), $turns),
            rotate(Bounds::new([7, 4, 0], [9, 6, 4]), $turns)
        );
    };
}
wall!(NORTH, COLD_NORTH, 0);
wall!(EAST, COLD_EAST, 1);
wall!(SOUTH, COLD_SOUTH, 2);
wall!(WEST, COLD_WEST, 3);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::StateId;

    #[test]
    fn only_opaque_faces_cover_matching_rectangles() {
        assert!(SLAB.covers_face(1, false, Bounds::FULL));
        assert!(!SLAB.covers_face(1, true, Bounds::FULL));
        assert!(UPPER_SLAB.covers_face(1, true, Bounds::FULL));
        let lower = SLAB.selection.boxes()[0];
        for axis in [0, 2] {
            for positive in [false, true] {
                assert!(SLAB.covers_face(axis, positive, lower));
                assert!(!SLAB.covers_face(axis, positive, Bounds::FULL));
                assert!(!UPPER_SLAB.covers_face(axis, positive, lower));
                assert!(!GLASS.covers_face(axis, positive, lower));
                assert!(!LEAVES.covers_face(axis, positive, lower));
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
            let Geometry::Parts(parts) = model.geometry else {
                panic!()
            };
            assert_eq!(model.collision, Shape::Empty);
            assert_eq!(model.lights.len(), 1);
            let off = StateId::from_key(&key.replace("true", "false"))
                .unwrap()
                .resolve()
                .model;
            assert!(off.lights.is_empty());
            assert_eq!(off.selection, model.selection);
            assert_eq!(
                model.lights[0].position,
                [x as f32 / 16., 12.5 / 16., z as f32 / 16.]
            );
            let head = parts.iter().find(|p| p.material == GLOWSTONE).unwrap();
            assert!(model.selection.boxes().contains(&head.bounds));
            assert_eq!(flame(head.bounds), model.lights[0]);
        }
    }
}
