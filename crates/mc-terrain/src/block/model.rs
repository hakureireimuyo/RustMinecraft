//! Game-owned model properties. Texture packs supply surface appearance only.
use super::{Part, Shape};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geometry {
    Invisible,
    Cube,
    Fluid,
    PlantInstance,
    Parts(&'static [Part]),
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
    Solid,
    Foliage,
    Ice,
    Water,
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
    pub selection: Shape,
    pub alpha: AlphaMode,
    pub medium: Medium,
    pub lights: &'static [PointLight],
}

impl Model {
    // Mask and Blend still share the existing translucent terrain pass.
    pub fn uses_translucent_pass(&self) -> bool {
        self.geometry == Geometry::Cube && self.alpha != AlphaMode::Opaque
    }
}

const fn model(geometry: Geometry, alpha: AlphaMode, medium: Medium) -> Model {
    Model {
        geometry,
        collision: match geometry {
            Geometry::Cube => Shape::FullCube,
            _ => Shape::Empty,
        },
        selection: match geometry {
            Geometry::Invisible | Geometry::Fluid => Shape::Empty,
            _ => Shape::FullCube,
        },
        alpha,
        medium,
        lights: &[],
    }
}

pub(super) const CUBE: Model = model(Geometry::Cube, AlphaMode::Opaque, Medium::Solid);
pub(super) const AIR: Model = model(Geometry::Invisible, AlphaMode::Opaque, Medium::Clear);
pub(super) const LEAVES: Model = model(Geometry::Cube, AlphaMode::Mask, Medium::Foliage);
pub(super) const GLASS: Model = model(Geometry::Cube, AlphaMode::Blend, Medium::Clear);
pub(super) const ICE: Model = model(Geometry::Cube, AlphaMode::Blend, Medium::Ice);
pub(super) const WATER: Model = model(Geometry::Fluid, AlphaMode::Blend, Medium::Water);
pub(super) const PLANT: Model = model(Geometry::PlantInstance, AlphaMode::Mask, Medium::Clear);
pub(super) const LIT_GLOWSTONE: Model = Model {
    lights: &[PointLight {
        position: [0.5; 3],
        linear_rgb: [1.0, 0.8, 0.5],
        intensity: 1.0,
        source_radius: 0.5,
        range: 15.0,
        casts_shadows: false,
    }],
    ..CUBE
};
