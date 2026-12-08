//! 输入状态。
//!
//! 核心设计：**事件 → 状态 → 逻辑**
//!
//! ```text
//! winit 事件 (KeyEvent / MouseMotion ...)     ← 平台相关，随时乱序到达
//!        │  只做记录
//!        ▼
//! InputState { keys: HashSet, mouse_delta }   ← 与平台无关的「当前状态」
//!        │  每帧读一次
//!        ▼
//! 相机 / 玩家逻辑                              ← 用 dt 做积分，帧率无关
//! ```
//!
//! 为什么不直接在事件回调里移动相机？
//! - 事件频率和帧率无关（鼠标可能是 1000Hz），逻辑会被撕成碎片
//! - 事件回调里拿不到 `dt`，移动速度会随事件频率变化
//! - 失焦、最小化时事件会停掉，状态模式能优雅处理（清空按键）
//!
//! 关于鼠标：
//! - `DeviceEvent::MouseMotion` 给的是**原始位移**（dx, dy），不受光标位置限制，
//!   适合视角控制；`WindowEvent::CursorMoved` 给的是绝对坐标，到窗口边缘就不动了。
//! - 所以标准做法是：抓住光标（`CursorGrabMode::Locked`）→ 只读原始位移。

use std::collections::HashSet;

use glam::Vec3;
use winit::keyboard::{KeyCode, PhysicalKey};

#[derive(Default)]
pub struct InputState {
    /// 当前按住的键（用**物理位置** KeyCode，和键盘布局无关：AZERTY 上 W 的位置也算 W）
    keys: HashSet<KeyCode>,
    /// 本帧新按下的键（用于开关类操作，例如 F3）
    pressed: HashSet<KeyCode>,
    /// 本帧累积的鼠标位移（像素）。每帧读完必须清零。
    pub mouse_delta: (f32, f32),
    pub left_clicked: bool,
}

impl InputState {
    pub fn on_key(&mut self, physical_key: PhysicalKey, pressed: bool) {
        let PhysicalKey::Code(code) = physical_key else {
            return; // 未知键（某些多媒体键）忽略
        };
        if pressed {
            // insert 返回 true 说明是「新按下」，而不是操作系统的按键重复
            if self.keys.insert(code) {
                self.pressed.insert(code);
            }
        } else {
            self.keys.remove(&code);
        }
    }

    /// 本帧是否刚刚按下（只在一帧内为真）
    pub fn just_pressed(&self, code: KeyCode) -> bool {
        self.pressed.contains(&code)
    }

    pub fn on_mouse_motion(&mut self, dx: f64, dy: f64) {
        self.mouse_delta.0 += dx as f32;
        self.mouse_delta.1 += dy as f32;
    }

    pub fn is_held(&self, code: KeyCode) -> bool {
        self.keys.contains(&code)
    }

    /// 把 WASD/空格/Shift 翻译成「移动意图」，各轴取值 -1 / 0 / 1。
    /// 返回 (右, 上, 前) —— 与相机局部坐标轴对应。
    pub fn movement_axes(&self) -> Vec3 {
        let mut right = 0.0;
        let mut up = 0.0;
        let mut forward = 0.0;

        if self.is_held(KeyCode::KeyW) {
            forward += 1.0;
        }

        if self.is_held(KeyCode::KeyS) {
            forward -= 1.0;
        }
        if self.is_held(KeyCode::KeyD) {
            right += 1.0;
        }
        if self.is_held(KeyCode::KeyA) {
            right -= 1.0;
        }
        if self.is_held(KeyCode::Space) {
            up += 1.0;
        }
        if self.is_held(KeyCode::ShiftLeft) {
            up -= 1.0;
        }

        Vec3::new(right, up, forward)
    }

    pub fn preview_axes(&self) -> Vec3 {
        let held = |a, b| (self.is_held(a) || self.is_held(b)) as i32;
        Vec3::new(
            (held(KeyCode::KeyD, KeyCode::ArrowRight) - held(KeyCode::KeyA, KeyCode::ArrowLeft))
                as f32,
            self.is_held(KeyCode::Space) as i32 as f32
                - self.is_held(KeyCode::ShiftLeft) as i32 as f32,
            (held(KeyCode::KeyW, KeyCode::ArrowUp) - held(KeyCode::KeyS, KeyCode::ArrowDown))
                as f32,
        )
    }

    /// 失焦时调用：否则「按住 W 切走窗口」会导致回来时角色自己一直往前走。
    pub fn clear_keys(&mut self) {
        self.keys.clear();
    }

    /// 每帧末尾调用，清掉本帧的瞬时量。
    pub fn end_frame(&mut self) {
        self.mouse_delta = (0.0, 0.0);
        self.left_clicked = false;
        self.pressed.clear();
    }
}
