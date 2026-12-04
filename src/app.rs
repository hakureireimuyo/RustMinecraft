//! 应用外壳：winit 的 `ApplicationHandler`。
//!
//! 职责：把「平台窗口事件」翻译成「游戏/渲染动作」，并驱动每一帧。
//!
//! 本模块会涉及的概念：
//! - 事件驱动模型：winit 0.30 用 `ApplicationHandler`（不是 `WindowEvent` 回调闭包了）
//! - 「每帧」从哪来：`about_to_wait` 里主动 `request_redraw`，或按固定时间步长 tick
//! - surface 生命周期：创建 / resize / minimise / suspend 时 surface 该不该重建
//! - 输入 → 状态 的转换（真正的逻辑不写在事件回调里，见 `input` 模块）
//!
//! TODO(第 2 步)：实现 `impl winit::application::ApplicationHandler for App`，
//! 并让它持有 `gpu::GpuContext` 与 `render::Renderer`。

pub struct App {
    // 将来会持有：
    //   gpu:     gpu::GpuContext,   // instance / surface / device / queue
    //   renderer: render::Renderer, // 管线与每帧绘制
    //   world:   world::World,
    //   player:  player::Player,
    //   input:   input::InputState,
}

impl App {
    pub fn new() -> Self {
        Self {}
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
