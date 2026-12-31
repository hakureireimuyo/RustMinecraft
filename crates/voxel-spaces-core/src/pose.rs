use crate::Error;
use glam::{DMat3, DQuat, DVec3, IVec3};
use simulation::Cell;

/// Rigid local-to-world transform. Translation locates the corner (0, 0, 0),
/// independently of any center of mass chosen by a physics host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    translation: DVec3,
    axes: DMat3,
}

impl Pose {
    pub const IDENTITY: Self = Self {
        translation: DVec3::ZERO,
        axes: DMat3::IDENTITY,
    };

    pub fn new(translation: DVec3, rotation: DQuat) -> Result<Self, Error> {
        let length = rotation.length();
        if !translation.is_finite() || !length.is_normal() {
            return Err(Error::InvalidPose);
        }
        let mut axes = DMat3::from_quat(rotation / length);
        // An exact quarter turn must not nudge a grid-plane ray into its neighbor.
        let rounded = DMat3::from_cols(
            axes.x_axis.round(),
            axes.y_axis.round(),
            axes.z_axis.round(),
        );
        if axes.abs_diff_eq(rounded, 8.0 * f64::EPSILON) {
            axes = rounded;
        }
        Ok(Self { translation, axes })
    }

    pub fn point_to_world(self, local: DVec3) -> DVec3 {
        self.translation + self.vector_to_world(local)
    }

    pub fn point_to_local(self, world: DVec3) -> DVec3 {
        self.vector_to_local(world - self.translation)
    }

    pub fn vector_to_world(self, local: DVec3) -> DVec3 {
        self.axes * local
    }

    pub fn vector_to_local(self, world: DVec3) -> DVec3 {
        self.axes.transpose() * world
    }

    pub fn cell_center(self, cell: Cell) -> DVec3 {
        self.point_to_world(IVec3::from_array(cell).as_dvec3() + 0.5)
    }
}
