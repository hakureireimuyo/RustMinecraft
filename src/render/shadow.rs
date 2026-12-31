//! Game-side shadow pass bindings. Projection and time calculations live in lighting-core.
pub(super) use lighting_core::shadow::*;

/// 阴影 pass 的每级级联矩阵。布局必须和 WGSL 的 CascadeMatrix 一致。
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CascadeUniform {
    pub view_proj: [[f32; 4]; 4],
}
