//! 指令输入条：底部一行输入框，上方显示最近一条反馈（帮助可能有多行）。

use crate::render::hud::Hud;

const SCALE: f32 = 2.0;
const ADVANCE: f32 = 8.0 * SCALE;
const LINE: f32 = ADVANCE + 4.0;
const MARGIN: f32 = 12.0;
const MAX_LINES: usize = 5;
const MAX_CHARS: usize = 64;

/// 控制台只读视图。`input` 为 `None` 表示只显示反馈（提交后输入条已关闭）。
#[derive(Clone, Copy, Default)]
pub struct ConsoleView<'a> {
    pub input: Option<&'a str>,
    pub message: Option<&'a str>,
}

pub fn draw(hud: &mut Hud, screen: (u32, u32), view: ConsoleView<'_>) {
    let (width, height) = (screen.0 as f32, screen.1 as f32);
    let bar_height = LINE + 8.0;
    let bar_top = height - bar_height - 8.0;

    if let Some(input) = view.input {
        hud.rect(0.0, bar_top, width, bar_height, [0.01, 0.02, 0.03, 0.86]);
        hud.rect(0.0, bar_top, width, 2.0, [0.45, 0.68, 1.0, 0.9]);
        // 只保留末尾一段，长指令也不会溢出屏幕。
        let shown: String = input
            .chars()
            .skip(input.chars().count().saturating_sub(MAX_CHARS))
            .collect();
        label(hud, MARGIN, bar_top + 6.0, &format!("{shown}|"));
    }

    let Some(message) = view.message else {
        return;
    };
    let lines: Vec<&str> = message.lines().take(MAX_LINES).collect();
    if lines.is_empty() {
        return;
    }
    let message_height = lines.len() as f32 * LINE + 6.0;
    let message_top = if view.input.is_some() {
        bar_top - message_height
    } else {
        bar_top + bar_height - message_height
    };
    hud.rect(0.0, message_top, width, message_height, [0.01, 0.02, 0.03, 0.78]);
    for (i, line) in lines.iter().enumerate() {
        label(hud, MARGIN, message_top + 3.0 + i as f32 * LINE, line);
    }
}

/// 先画一层偏移的暗色再画正文，亮天空下也能看清。
fn label(hud: &mut Hud, x: f32, y: f32, text: &str) {
    hud.text(x + 2.0, y + 2.0, SCALE, [0.0, 0.0, 0.0, 0.75], text);
    hud.text(x, y, SCALE, [1.0, 1.0, 1.0, 1.0], text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_input_keeps_the_tail_visible() {
        let input = "x".repeat(MAX_CHARS + 10);
        let tail: String = input
            .chars()
            .skip(input.chars().count().saturating_sub(MAX_CHARS))
            .collect();
        assert_eq!(tail.chars().count(), MAX_CHARS);
        assert!(input.ends_with(&tail));
    }
}
