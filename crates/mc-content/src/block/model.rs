//! Immutable runtime representation compiled from the Blender model library.
use super::{Bounds, MeshNode, Shape};
use glam::{Mat3, Quat, Vec3};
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
    /// Orthonormal local-to-cell rotation. Cardinal turns use exact axis permutations.
    pub axes: Mat3,
    pub offset: Vec3,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            axes: Mat3::IDENTITY,
            offset: Vec3::ZERO,
        }
    }
}

impl Placement {
    pub fn point(self, p: Vec3) -> Vec3 {
        self.axes * p + self.offset
    }

    pub fn inverse_point(self, p: Vec3) -> Vec3 {
        self.axes.transpose() * (p - self.offset)
    }

    pub fn inverse_vector(self, v: Vec3) -> Vec3 {
        self.axes.transpose() * v
    }

    pub fn rotation(self) -> Quat {
        Quat::from_mat3(&self.axes)
    }

    pub fn around_pivot(self, pivot: Vec3, rotation: Quat, translation: Vec3) -> Self {
        Self {
            axes: self.axes * Mat3::from_quat(rotation),
            offset: self.point(pivot - rotation * pivot + translation),
        }
    }

    pub(super) fn tilted(shift: Vec3, tilt: f32) -> Self {
        let axes = Mat3::from_rotation_x(tilt);
        let center = Vec3::splat(0.5);
        Self {
            axes,
            offset: center + shift / 16.0 - axes * center,
        }
    }

    pub(super) fn facing(self, direction: super::Facing, cells: [u8; 3]) -> Self {
        use super::Facing::*;
        let [w, _, d] = cells.map(f32::from);
        let (turn, shift) = match direction {
            North => (Mat3::IDENTITY, Vec3::ZERO),
            East => (
                Mat3::from_cols(Vec3::Z, Vec3::Y, -Vec3::X),
                Vec3::new(d, 0.0, 0.0),
            ),
            South => (
                Mat3::from_cols(-Vec3::X, Vec3::Y, -Vec3::Z),
                Vec3::new(w, 0.0, d),
            ),
            West => (
                Mat3::from_cols(-Vec3::Z, Vec3::Y, Vec3::X),
                Vec3::new(0.0, 0.0, w),
            ),
        };
        Self {
            axes: turn * self.axes,
            offset: turn * self.offset + shift,
        }
    }

    pub(super) fn hinged(pivot: Vec3) -> Self {
        let axes = Mat3::from_cols(Vec3::Z, Vec3::Y, -Vec3::X);
        let flat = Vec3::new(pivot.x, 0.0, pivot.z);
        Self {
            axes,
            offset: flat - axes * flat,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PointLight {
    pub name: Arc<str>,
    /// Index into the shared model nodes. The root and fixed cube have no moving node.
    pub node: Option<u8>,
    /// Position and radii in blocks, relative to the minimum corner.
    pub position: Vec3,
    pub linear_rgb: Vec3,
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
