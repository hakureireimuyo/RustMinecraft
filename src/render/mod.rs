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
use crate::gpu::buffer::Vertex;
use crate::render::mesh::GpuMesh;

pub mod mesh;
pub mod pipeline;

pub struct Renderer {
    triangle_pipeline: wgpu::RenderPipeline,
    triangle_mesh: GpuMesh,
}

impl Renderer {
    pub fn new(gpu: &GpuContext) -> Self {
        Self {
            triangle_pipeline: pipeline::create_triangle_pipeline(gpu),
            triangle_mesh: GpuMesh::from_vertices(&gpu.device, "triangle-vertices", &TRIANGLE),
        }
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
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,    // 只对 3D texture 有意义
                    resolve_target: None, // MSAA 解析目标，本步没有
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None, // 第 4 步加入深度缓冲
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // 绑定管线（配方）→ 绑定顶点数据（原料）→ 画。
            // 这个顺序不固定死：GPU 状态只要没变就不用重复设置，
            // 但「pipeline 里的顶点布局」和「绑定的 buffer」必须匹配。
            pass.set_pipeline(&self.triangle_pipeline);
            self.triangle_mesh.draw(&mut pass);
        }

        // ---- 3. 提交 + 呈现 ----
        gpu.queue.submit(std::iter::once(encoder.finish()));
        // wgpu 30 起，present 挂在 Queue 上（旧版本是 frame.present()）。
        gpu.queue.present(frame);
    }
}

/// 第 3 步的三角形顶点，直接写在裁剪空间附近（x/y ∈ [-1,1]）。
///
/// 关键点：**顺时针还是逆时针**。
/// 把这三个点按顺序连起来（上 → 左下 → 右下），在 y 朝上的坐标系里是**逆时针**，
/// 因此满足 pipeline 的 `front_face: Ccw` + `cull_mode: Back`，屏幕上看得到它。
/// 如果调换顺序变成顺时针，GPU 会认为这是背面并整片剔除 —— 屏幕上只剩清屏色，
/// 而且**不会有任何报错**。这是新手最典型的「什么都没画出来」原因。
///
/// 三个顶点给三种颜色：光栅化时 GPU 会在三角形内部做线性插值，形成渐变。
const TRIANGLE: [Vertex; 3] = [
    // 顶部：偏红
    Vertex {
        position: [0.0, 0.5, 0.0],
        color: [1.0, 0.25, 0.2],
    },
    // 左下：偏绿
    Vertex {
        position: [-0.5, -0.5, 0.0],
        color: [0.2, 1.0, 0.35],
    },
    // 右下：偏蓝
    Vertex {
        position: [0.5, -0.5, 0.0],
        color: [0.25, 0.4, 1.0],
    },
];
