//! 管线创建。
//!
//! 一条 `RenderPipeline` = 「怎么把顶点变成像素」的完整配方，创建开销大（编译 shader + 校验状态），
//! 因此初始化时建一次，之后每帧复用。它冻结了：
//! - 顶点输入布局
//! - 顶点/片元 shader 与 entry point
//! - 图元组装：topology / front_face / cull_mode
//! - 深度测试规则
//! - 颜色混合与写掩码

use crate::gpu::GpuContext;
use crate::gpu::buffer::Vertex;

/// 深度缓冲格式。`Depth32Float` 精度高、不占带宽太多，是 3D 游戏的默认选择。
/// （`Depth24Plus` 也常用；`Depth24PlusStencil8` 只在需要模板缓冲时用。）
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// 把「管线」和「与它配套的绑定组布局」一起返回：
/// 创建 `BindGroup` 必须用同一个 layout，分散持有容易配错。
pub struct BasicPipeline {
    pub pipeline: wgpu::RenderPipeline,
    pub bind_group_layout: wgpu::BindGroupLayout,
}

pub fn create_basic_pipeline(gpu: &GpuContext) -> BasicPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cube-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/cube.wgsl").into()),
        });

    // 绑定组布局 = 「shader 里的 @group(n) @binding(m) 各是什么类型的资源」。
    // 这里只有一个 uniform buffer：group 0 / binding 0。
    let bind_group_layout =
        gpu.device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("globals-bind-group-layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    // 哪些 shader 阶段能看见它（尽量给窄一点，利于驱动优化）
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false, // true 用于「一个 buffer 存多个物体数据」
                        min_binding_size: None,
                    },
                    count: None, // 非数组
                }],
            });

    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("basic-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

    let pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("basic-pipeline"),
            layout: Some(&layout),

            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(Vertex::layout())],
            },

            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                // 逆时针 = 正面（数据里的绕序必须与此一致，否则整片消失）
                front_face: wgpu::FrontFace::Ccw,
                // 剔除背面：立方体每帧能省掉约一半光栅化；MC 里更是生死攸关
                cull_mode: Some(wgpu::Face::Back),
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },

            // 深度测试：只有「比已写入的深度更近」的像素才通过。
            // 没有它，后画的三角形会盖住先画的，立方体内部会互相穿透。
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                // wgpu 30：这两个字段变成了 Option
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),

            multisample: wgpu::MultisampleState::default(),

            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: gpu.config.format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),

            multiview_mask: None,
            cache: None,
        });

    BasicPipeline {
        pipeline,
        bind_group_layout,
    }
}
