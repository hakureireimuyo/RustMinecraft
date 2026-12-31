//! Resolve a ray against authored shapes and control the resulting object's transient pose.
mod controls;
mod selection;

pub use controls::{Controls, MAX_TARGETS, NodePose, Target};
pub use selection::{REACH, target, target_in_grid};
