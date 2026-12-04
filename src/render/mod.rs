//! 渲染层：把 CPU 侧几何变成 GPU draw call。
//!
//! 一帧的固定套路（本步看到的是最简版本：只清屏，不画三角形）：
//!
//! ```text
//! surface.get_current_texture()      → 拿到这一帧的画面（swapchain image）
//! encoder ─ render_pass(begin/end)   → 录制命令：set_pipeline / set_bind_group / draw
//! queue.submit([encoder.finish()])   → 提交给 GPU
//! frame.present()                    → 呈现到屏幕
//! ```
//!
//! 概念清单：
//! - RenderPass：一次绘制作用域（颜色附件 + 深度附件 + viewport + scissor）
//! - Pipeline：vertex/fragment shader + 顶点布局 + 深度/混合/裁剪状态，创建昂贵 → 缓存复用
//! - BindGroup：把 uniform / texture / sampler 按「组号 @group(n)」绑给 shader
//! - Depth buffer：从第 3 步开始必须有；wgpu 的 NDC 是 z ∈ [0,1]、y 朝上
//! - 面剔除（cull mode）与**绕序（winding order）**：三角形顶点顺序决定正反面
//!
//! 注意 `LoadOp` / `StoreOp`：
//! - `LoadOp::Clear(color)` 表示「本帧开头把附件涂成这个颜色」，
//!   对颜色附件来说就是清屏；`LoadOp::Load` 则保留上一帧内容。
//! - `StoreOp::Store` 表示计算结果写回显存；`Discard` 表示用完即弃（深度缓冲常用）。

use crate::gpu::GpuContext;

pub mod mesh;
pub mod pipeline;

pub struct Renderer {
    // 第 3 步开始会在这里挂：depth_texture、block_pipeline、camera_bind_group …
}

impl Renderer {
    pub fn new(_gpu: &GpuContext) -> Self {
        Self {}
    }

    pub fn render(&mut self, gpu: &mut GpuContext) {
        // ---- 1. 取帧：向交换链要一张可写的 texture ----
        // wgpu 30 把结果拆成了枚举，每种失败原因对应不同处理策略。
        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            // 交换链参数过期（窗口尺寸/显示器变化）→ 重新配置后下一帧再来
            wgpu::CurrentSurfaceTexture::Outdated => {
                log::debug!("surface outdated, reconfiguring");
                gpu.reconfigure();
                return;
            }
            // surface 本身失效（如从休眠中恢复）→ 严格来说需要重建 surface，
            // 这里先重新配置试试；不行的话后面再加重建逻辑。
            wgpu::CurrentSurfaceTexture::Lost => {
                log::warn!("surface lost");
                gpu.reconfigure();
                return;
            }
            // 超时 / 窗口被遮挡（最小化）：直接跳过这一帧
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return,
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("surface validation error");
                return;
            }
        };

        // TextureView 是「这张图要怎么被访问」的句柄；默认 view 就是整张图、单一 mip / layer。
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // ---- 2. 录制命令 ----
        let mut encoder =
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame-encoder"),
                });

        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,     // 只对 3D texture 有意义
                    resolve_target: None,  // MSAA 解析目标，本步没有
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None, // 第 3 步加入深度缓冲
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // 第 3 步在这里：pass.set_pipeline(...); pass.draw(0..3, 0..1);
        }

        // ---- 3. 提交 + 呈现 ----
        gpu.queue.submit(std::iter::once(encoder.finish()));
        // wgpu 30 起，present 挂在 Queue 上（旧版本是 frame.present()）。
        gpu.queue.present(frame);
    }
}
