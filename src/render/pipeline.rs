//! 管线创建辅助。
//!
//! 一条 `RenderPipeline` = 固定的「怎么把顶点变成像素」的完整配方，创建开销大（要编译 shader、
//! 校验状态），所以**在初始化时创建一次，之后每帧复用**。
//!
//! 一个 pipeline 里冻结了这些东西：
//! - 顶点输入布局（哪个 buffer 的哪几个字节喂给哪个 `@location`）
//! - 顶点/片元 shader 与 entry point
//! - 图元组装：topology（三角形列表）、front_face（CCW/CW）、cull_mode（剔除背面）
//! - 深度/模板状态（本步为 None，第 4 步加）
//! - 多重采样、颜色混合、写掩码

use crate::gpu::GpuContext;
use crate::gpu::buffer::Vertex;

pub fn create_triangle_pipeline(gpu: &GpuContext) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("triangle-shader"),
            // 用 include_str! 在编译期把 .wgsl 塞进二进制（比 include_wgsl! 更通用，且能自定义文件位置）
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/triangle.wgsl").into()),
        });

    // 管线布局 = 「shader 能看见哪些资源」。这个三角形不用任何 uniform/texture，所以是空的。
    // 显式声明（而不是传 None 让 wgpu 猜）能保证将来加 bind group 时行为可控。
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("triangle-pipeline-layout"),
            bind_group_layouts: &[],
            // wgpu 30：push constant 这个 Vulkan 概念改名为 immediate data，
            // 字段也从 `push_constant_ranges` 变成字节数 `immediate_size`。
            immediate_size: 0,
        });

    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("triangle-pipeline"),
            layout: Some(&layout),

            vertex: wgpu::VertexState {
                module: &shader,
                // entry_point 在 wgpu 23+ 变成了 Option<&str>；None 表示「自动选唯一的入口」
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                // wgpu 30：buffers 是 &[Option<Layout>]，允许某些 slot 留空
                buffers: &[Some(Vertex::layout())],
            },

            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None, // 只有 strip 拓扑才需要
                // 面的朝向由「顶点在屏幕上绕行方向」决定：
                //   逆时针 (CCW) = 正面（wgpu/WebGPU 沿用 OpenGL 习惯）
                front_face: wgpu::FrontFace::Ccw,
                // 剔除背面：省掉一半光栅化工作。MC 里几乎每个方块面都靠这个不画反面。
                cull_mode: Some(wgpu::Face::Back),
                unclipped_depth: false, // true 可关掉 near/far 裁剪，做阴影/深度特效用
                polygon_mode: wgpu::PolygonMode::Fill, // Line 可做线框调试
                conservative: false,
            },

            // 第 4 步：这里会换成 Some(DepthStencilState { ... })
            depth_stencil: None,

            multisample: wgpu::MultisampleState::default(), // count = 1，不开 MSAA

            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    // 必须和 surface 的 format 一致，否则校验层报错
                    format: gpu.config.format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),

            multiview_mask: None,
            cache: None,
        })
}
