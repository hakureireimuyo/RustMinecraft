//! GPU 上下文层 —— 所有 wgpu 生命周期对象集中在这里，别处不直接 new。
//!
//! wgpu 初始化是一条固定链，记住它 = 理解现代显式图形 API 的一半：
//!
//! ```text
//! Instance  → 选后端（Vulkan / DX12 / Metal / GL）
//!    ↓
//! Surface   → 承接窗口画面（由窗口创建）
//!    ↓
//! Adapter   → 物理 GPU + 能力查询（limits / features / format）
//!    ↓
//! Device    → 逻辑设备：创建 buffer / texture / pipeline（异步，需 pollster 或 async）
//! Queue     → 命令队列：提交 command buffer、写 buffer
//! ```
//!
//! 与 OpenGL 的关键区别：**没有全局状态**。GL 里 `glBindTexture` 一调，后面的绘制就受影响；
//! wgpu 里每个资源都必须显式出现在 render pass / bind group 里，编译器（校验层）会替你把关。
//!
//! TODO(第 2 步)：实现 `GpuContext::new(window)` 与 `resize()`、`surface_config`。

pub mod buffer;

pub struct GpuContext {
    // instance: wgpu::Instance,
    // surface:  wgpu::Surface<'static>,
    // adapter:  wgpu::Adapter,
    // device:   wgpu::Device,
    // queue:    wgpu::Queue,
    // config:   wgpu::SurfaceConfiguration,
}
