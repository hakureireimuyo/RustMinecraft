//! 输入状态。
//!
//! 设计要点：
//! - **事件 → 状态**：窗口回调里只更新状态（按下/松开/鼠标位移），游戏逻辑再读状态。
//!   这样逻辑与平台事件解耦，也能做「按住连续触发」与「单次触发」的区分。
//! - `KeyCode::KeyW` 这类**物理位置**（键盘布局无关），不是 `Character`
//! - 鼠标：`DeviceEvent::MouseMotion` 给的是原始位移（dx, dy），比 `CursorMoved` 更适合视角控制
//! - 鼠标捕获：`set_cursor_grab(CursorGrabMode::Locked)` + `set_cursor_visible(false)`
//! - 帧间累积量：`mouse_delta` 每帧读完要清空
//!
//! TODO(第 4 步)：`InputState::on_key / on_mouse_motion / end_frame()`。

pub struct InputState {
    // keys: HashSet<KeyCode>, mouse_delta: Vec2, mouse_buttons: ...
}
