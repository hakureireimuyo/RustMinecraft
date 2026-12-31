//! 视锥剔除（frustum culling）。
//!
//! 相机只能看到视野锥体内部的东西。把整个世界分成区块 AABB，
//! 与 6 个裁剪平面做「粗检测」，完全在外的区块直接跳过 —— 连 draw call 都不发。
//!
//! # 平面怎么来
//!
//! 从 `view_proj` 矩阵的**行**直接读出 6 个平面（Gribb-Hartmann 方法）：
//!
//! ```text
//! left   = row3 + row0
//! right  = row3 - row0
//! bottom = row3 + row1
//! top    = row3 - row1
//! near   = row2          （wgpu 的深度是 [0,1]，near 就是 row2）
//! far    = row3 - row2
//! ```
//!
//! ⚠️ 深度范围不同，near 的公式就不同：
//! OpenGL 用 [-1,1] 时 near = row3 + row2。写错的话表现为「近处物体被裁掉一部分」。
//!
//! # 为什么用「正点」测试
//!
//! 对每个平面只需要判断 AABB 的**最靠外那个角**（p-vertex）是否在平面内侧；
//! 如果最靠外的角都在外侧，整个盒子必然在外侧。一次测试 1 个点而不是 8 个。

use glam::{Mat4, Vec3, Vec4};

pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    pub fn from_view_proj(m: Mat4) -> Self {
        // glam 的 Mat4 是列主序，所以「行」要这样取
        let r0 = Vec4::new(m.x_axis.x, m.y_axis.x, m.z_axis.x, m.w_axis.x);
        let r1 = Vec4::new(m.x_axis.y, m.y_axis.y, m.z_axis.y, m.w_axis.y);
        let r2 = Vec4::new(m.x_axis.z, m.y_axis.z, m.z_axis.z, m.w_axis.z);
        let r3 = Vec4::new(m.x_axis.w, m.y_axis.w, m.z_axis.w, m.w_axis.w);

        let raw = [
            r3 + r0, // left
            r3 - r0, // right
            r3 + r1, // bottom
            r3 - r1, // top
            r2,      // near（z ∈ [0,1]）
            r3 - r2, // far
        ];

        // 归一化，让 distance 是真实距离
        let mut planes = [Vec4::ZERO; 6];
        for (i, p) in raw.iter().enumerate() {
            let len = Vec3::new(p.x, p.y, p.z).length();
            planes[i] = if len > 1e-6 { *p / len } else { *p };
        }

        Self { planes }
    }

    /// AABB 是否与视锥相交（保守判断：可能包含少量假阳性，但不会漏掉可见物体）
    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        for p in &self.planes {
            // p-vertex：在平面法线方向上最远的那个角
            let v = Vec3::new(
                if p.x >= 0.0 { max.x } else { min.x },
                if p.y >= 0.0 { max.y } else { min.y },
                if p.z >= 0.0 { max.z } else { min.z },
            );
            if p.x * v.x + p.y * v.y + p.z * v.z + p.w < 0.0 {
                return false;
            }
        }
        true
    }
}
