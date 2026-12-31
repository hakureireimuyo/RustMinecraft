//! 进入世界前独立绘制，进度由实际调度结果驱动，动画只使用界面时间。

use crate::render::hud::Hud;

#[derive(Clone, Copy)]
pub struct LoadingView<'a> {
    pub title: &'a str,
    pub status: &'a str,
    pub progress: f32,
    pub elapsed: f32,
}

pub fn draw(hud: &mut Hud, screen: (u32, u32), view: LoadingView<'_>) {
    let (width, height) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
    let scale = (width / 640.0).min(height / 360.0).max(0.1);
    let ox = (width - 640.0 * scale) * 0.5;
    let oy = (height - 360.0 * scale) * 0.5;
    let px = |x: f32| ox + x * scale;
    let py = |y: f32| oy + y * scale;
    let rect = |hud: &mut Hud, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]| {
        hud.rect(px(x), py(y), w * scale, h * scale, color);
    };
    let text = |hud: &mut Hud, x: f32, y: f32, size: f32, color: [f32; 4], value: &str| {
        hud.text(px(x), py(y), size * scale, color, value);
    };

    hud.rect(0.0, 0.0, width, height, [0.008, 0.014, 0.024, 1.0]);
    let panel = (120.0, 116.0, 400.0, 128.0);
    rect(
        hud,
        panel.0 + 4.0,
        panel.1 + 5.0,
        panel.2,
        panel.3,
        [0.0, 0.0, 0.0, 0.42],
    );
    rect(
        hud,
        panel.0,
        panel.1,
        panel.2,
        panel.3,
        [0.58, 0.5, 0.3, 0.82],
    );
    rect(
        hud,
        panel.0 + 1.0,
        panel.1 + 1.0,
        panel.2 - 2.0,
        panel.3 - 2.0,
        [0.025, 0.043, 0.06, 0.98],
    );

    let heading = "LOADING WORLD";
    text(hud, 140.0, 129.0, 1.55, [1.0, 0.92, 0.72, 1.0], heading);
    text(
        hud,
        140.0,
        150.0,
        0.78,
        [0.62, 0.8, 0.83, 1.0],
        &ascii(view.title),
    );

    let progress = view.progress.clamp(0.0, 1.0);
    rect(hud, 140.0, 170.0, 360.0, 16.0, [0.025, 0.035, 0.045, 1.0]);
    rect(hud, 142.0, 172.0, 356.0, 12.0, [0.07, 0.105, 0.125, 1.0]);
    let fill = bar_fill_pixels(progress, 356.0);
    if fill > 0.0 {
        rect(hud, 142.0, 172.0, fill, 12.0, [0.92, 0.7, 0.27, 1.0]);
    }
    let percent = format!("{}%", (progress * 100.0).round() as u32);
    let percent_x = 320.0 - hud.text_width(0.76, &percent) * 0.5;
    text(
        hud,
        percent_x + 1.0,
        174.0,
        0.76,
        [0.0, 0.0, 0.0, 0.8],
        &percent,
    );
    text(
        hud,
        percent_x,
        173.0,
        0.76,
        [1.0, 0.96, 0.84, 1.0],
        &percent,
    );

    text(
        hud,
        140.0,
        199.0,
        0.75,
        [0.88, 0.9, 0.86, 1.0],
        &ascii(view.status),
    );
    let elapsed = format!("{:.1}S", view.elapsed.max(0.0));
    let elapsed_x = 480.0 - hud.text_width(0.68, &elapsed);
    text(
        hud,
        elapsed_x,
        199.0,
        0.68,
        [0.55, 0.66, 0.68, 1.0],
        &elapsed,
    );
    // 即使某一批数据正在等待磁盘或 GPU，也能看出窗口在继续刷新。
    for i in 0..5 {
        let phase = view.elapsed * 5.0 - i as f32 * 0.8;
        let lift = phase.sin().max(0.0);
        rect(
            hud,
            299.0 + i as f32 * 9.0,
            225.0 - 5.0 * lift,
            6.0,
            6.0,
            [0.92, 0.7, 0.27, 0.35 + lift * 0.65],
        );
    }
}

fn ascii(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii() && !ch.is_control() {
                ch
            } else {
                '?'
            }
        })
        .collect()
}

fn bar_fill_pixels(progress: f32, width: f32) -> f32 {
    width * progress.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_clamps_and_maps_to_pixel_width() {
        assert_eq!(bar_fill_pixels(-1.0, 200.0), 0.0);
        assert_eq!(bar_fill_pixels(0.25, 200.0), 50.0);
        assert_eq!(bar_fill_pixels(2.0, 200.0), 200.0);
    }
}
