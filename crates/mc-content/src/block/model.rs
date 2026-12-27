//! Immutable runtime representation compiled from the Blender model library.
use super::{Bounds, MeshNode, Shape};
use std::sync::Arc;
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Invisible,
    Cube,
    Fluid,
    PlantInstance,
    Mesh(Arc<[MeshNode]>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medium {
    Clear,
    Glass(GlassTint),
    Solid,
    Foliage,
    Ice,
    Water,
}

/// Near-field material indices. Zero is reserved for empty space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GlassTint {
    Clear = 4,
    Red = 1,
    Green = 2,
    Blue = 3,
}

impl GlassTint {
    pub const ALL: [Self; 4] = [Self::Clear, Self::Red, Self::Green, Self::Blue];

    /// Linear RGB transmittance at one block of thickness, independent of texture opacity.
    pub fn transmission(self) -> [f32; 3] {
        match self {
            Self::Clear => [0.8; 3],
            Self::Red => [0.92, 0.16, 0.09],
            Self::Green => [0.14, 0.90, 0.22],
            Self::Blue => [0.10, 0.32, 0.94],
        }
    }

    pub fn absorption(self) -> [f32; 3] {
        self.transmission().map(|t| -t.ln())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Columns of the local-to-cell rotation. Cardinal turns use exact axis permutations.
    pub axes: [[f32; 3]; 3],
    pub offset: [f32; 3],
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            offset: [0.; 3],
        }
    }
}

impl Placement {
    pub fn point(self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let [a, b, c] = self.axes;
        std::array::from_fn(|i| a[i] * x + b[i] * y + c[i] * z + self.offset[i])
    }

    pub(super) fn tilted(shift: [f32; 3], tilt: f32) -> Self {
        let (s, c) = tilt.sin_cos();
        let mut pose = Self {
            axes: [[1., 0., 0.], [0., c, s], [0., -s, c]],
            offset: [0.; 3],
        };
        let center = pose.point([0.5; 3]);
        pose.offset = std::array::from_fn(|i| 0.5 + shift[i] / 16. - center[i]);
        pose
    }

    pub(super) fn facing(self, direction: super::Facing, cells: [u8; 3]) -> Self {
        use super::Facing::*;
        let turn = |[x, y, z]: [f32; 3], [w, _, d]: [f32; 3]| match direction {
            North => [x, y, z],
            East => [d - z, y, x],
            South => [w - x, y, d - z],
            West => [z, y, w - x],
        };
        Self {
            axes: self.axes.map(|v| turn(v, [0.; 3])),
            offset: turn(self.offset, cells.map(f32::from)),
        }
    }

    pub(super) fn hinged([x, _, z]: [f32; 3]) -> Self {
        Self {
            axes: [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]],
            offset: [x + z, 0., z - x],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PointLight {
    pub name: Arc<str>,
    /// Index into the shared model nodes. The root and fixed cube have no moving node.
    pub node: Option<u8>,
    /// Position and radii in blocks, relative to the minimum corner.
    pub position: [f32; 3],
    pub linear_rgb: [f32; 3],
    /// Relative intensity. The scalar prototype saturates at 1.
    pub intensity: f32,
    pub source_radius: f32,
    pub range: f32,
    pub casts_shadows: bool,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub placement: Placement,
    pub powered: bool,
    pub(super) solid_box: Option<Bounds>,
    pub geometry: Geometry,
    pub collision: Shape,
    pub(super) selection: Option<Shape>,
    pub cells: [u8; 3],
    pub(super) members: Box<[([i32; 3], super::StateId)]>,
    pub alpha: AlphaMode,
    pub medium: Medium,
    pub lights: Box<[PointLight]>,
}

impl Model {
    pub fn active_lights(&self) -> &[PointLight] {
        if self.powered { &self.lights } else { &[] }
    }

    pub fn selection(&self) -> &Shape {
        self.selection.as_ref().unwrap_or(&self.collision)
    }

    /// Does an opaque boundary face cover the entire target rectangle?
    pub fn covers_face(&self, axis: usize, positive: bool, target: Bounds) -> bool {
        if self.alpha != AlphaMode::Opaque {
            return false;
        }
        match &self.geometry {
            Geometry::Cube => true,
            Geometry::Mesh(_) => self.solid_box.is_some_and(|b| {
                let touches = if positive {
                    b.max[axis] == 16
                } else {
                    b.min[axis] == 0
                };
                touches
                    && (0..3).all(|i| {
                        i == axis || (b.min[i] <= target.min[i] && b.max[i] >= target.max[i])
                    })
            }),
            _ => false,
        }
    }

    // Masked fragments use the depth-writing terrain pass and its alpha cutoff.
    pub fn uses_translucent_pass(&self) -> bool {
        self.geometry == Geometry::Cube && self.alpha == AlphaMode::Blend
    }
}
