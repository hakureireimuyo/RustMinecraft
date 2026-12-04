//! 渲染层：把 CPU 侧几何变成 GPU draw call。
//!
//! 一帧的固定套路（第 2 步就能看到最简版本）：
//!
//! ```text
//! surface.get_current_texture()      → 拿到这一帧的画面（backend buffer）
//! encoder  ─ render_pass(begin/end)  → 录制命令：set_pipeline / set_bind_group / draw
//! queue.submit([encoder.finish()])   → 提交
//! texture.present()                  → 呈现到屏幕
//! ```
//!
//! 概念清单：
//! - RenderPass：一次绘制作用域（颜色附件 + 深度附件 + viewport + scissor）
//! - Pipeline：vertex/fragment shader + 顶点布局 + 深度/混合/裁剪状态，创建昂贵 → 缓存复用
//! - BindGroup：把 uniform / texture / sampler 按「组号 @group(n)」绑给 shader
//! - Depth buffer：从第 4 步开始必须有；wgpu 的 NDC 是 z ∈ [0,1]、y 朝上
//! - 面剔除（cull mode）与**绕序（winding order）**：三角形顶点顺序决定正反面
//!
//! TODO(第 2 步)：`Renderer::new(gpu)` + `Renderer::render(gpu, view, camera)`。

pub mod mesh;
pub mod pipeline;

pub struct Renderer {
    // depth_texture, block_pipeline, block_bind_group ...
}
