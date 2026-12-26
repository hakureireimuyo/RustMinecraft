//! 界面层：只负责"把状态画成屏幕上的东西"，不持有游戏状态。

pub mod console;
pub mod debug_overlay;
pub mod frontend;
pub mod inventory;
pub mod loading;
pub mod menu;

use crate::metrics::Trends;

/// 一帧要画的叠加内容。
///
/// 渲染器只负责"按顺序画出来"，不关心这些内容从哪来；三种叠加互斥，
/// 优先级为 菜单 > 性能曲线 > 调试文字。指令输入条独立，永远叠在最上面。
#[derive(Default)]
pub struct UiFrame<'a> {
    pub inventory: Option<inventory::View<'a>>,
    pub overlay: Option<&'a str>,
    pub trends: Option<&'a Trends>,
    pub menu: Option<menu::MenuView<'a>>,
    pub loading: Option<loading::LoadingView<'a>>,
    pub console: Option<console::ConsoleView<'a>>,
}

impl UiFrame<'_> {
    pub fn is_empty(&self) -> bool {
        self.inventory.is_none()
            && self.overlay.is_none()
            && self.trends.is_none()
            && self.menu.is_none()
            && self.loading.is_none()
            && self.console.is_none()
    }
}
