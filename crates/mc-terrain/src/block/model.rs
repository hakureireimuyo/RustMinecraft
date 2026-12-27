//! Immutable runtime representation compiled from the Blender model library.
use super::{Bounds, Part, Shape};
#[derive(Debug, PartialEq, Eq)]
pub enum Geometry {
    Invisible,
    Cube,
    Fluid,
    PlantInstance,
    Parts(Box<[Part]>),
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
pub struct PointLight {
    /// Position and radii in blocks, relative to the minimum corner.
    pub position: [f32; 3],
    pub linear_rgb: [f32; 3],
    /// Relative intensity. The scalar prototype saturates at 1.
    pub intensity: f32,
    pub source_radius: f32,
    pub range: f32,
    pub casts_shadows: bool,
}

#[derive(Debug)]
pub struct Model {
    pub geometry: Geometry,
    pub collision: Shape,
    pub(super) selection: Option<Shape>,
    pub cells: [u8; 3],
    pub alpha: AlphaMode,
    pub medium: Medium,
    /// Offset from an attached block to the cell supporting it.
    pub support_offset: Option<[i32; 3]>,
    pub lights: Box<[PointLight]>,
}

impl Model {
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
            Geometry::Parts(parts) => parts.iter().any(|part| {
                if !part.triangles.is_empty() {
                    return false;
                }
                let b = part.bounds;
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

    pub fn supports_attachment(&self) -> bool {
        self.geometry == Geometry::Cube
    }

    // Masked fragments use the depth-writing terrain pass and its alpha cutoff.
    pub fn uses_translucent_pass(&self) -> bool {
        self.geometry == Geometry::Cube && self.alpha == AlphaMode::Blend
    }
}
