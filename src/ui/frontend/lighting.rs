//! 标题页与暂停菜单共用的光影选择页，绘制和命中共用同一组矩形。
use super::{Action, Canvas, Hud, KeyCode, Rect, Settings, button, panel, vtext, vtext_shadow};
use crate::settings::Lighting;

const PRESETS: [Lighting; 3] = [Lighting::Classic, Lighting::Enhanced, Lighting::Mellow];
const EFFECTS: [Action; 5] = [
    Action::Atmosphere,
    Action::Aerial,
    Action::Shadows,
    Action::Parallax,
    Action::Surface,
];
const BACK: Rect = Rect::new(450., 267., 112., 24.);

fn presets() -> impl Iterator<Item = (Rect, Lighting)> {
    PRESETS
        .into_iter()
        .enumerate()
        .map(|(i, preset)| (Rect::new(78., 99. + i as f32 * 55., 232., 27.), preset))
}

fn effects() -> impl Iterator<Item = (Rect, Action)> {
    EFFECTS
        .into_iter()
        .enumerate()
        .map(|(i, effect)| (Rect::new(330., 99. + i as f32 * 31., 232., 25.), effect))
}

pub(crate) fn hit(screen: (u32, u32), cursor: (f64, f64)) -> Option<(Action, i32)> {
    let (x, y) = Canvas::new(screen).to_virtual(cursor)?;
    if BACK.contains(x, y) {
        return Some((Action::Back, 1));
    }
    for (rect, preset) in presets() {
        if rect.contains(x, y) {
            return Some((Action::Preset(preset), 1));
        }
    }
    effects()
        .find(|(rect, _)| rect.contains(x, y))
        .map(|(rect, action)| {
            let direction = if x < rect.x + rect.w * 0.5 { -1 } else { 1 };
            (action, direction)
        })
}

pub(crate) fn key(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Escape => Some(Action::Back),
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(Action::Preset(PRESETS[0])),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(Action::Preset(PRESETS[1])),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(Action::Preset(PRESETS[2])),
        _ => None,
    }
}

pub(crate) fn draw(hud: &mut Hud, screen: (u32, u32), settings: &Settings, hover: Option<Action>) {
    let c = Canvas::new(screen);
    panel(hud, c, Rect::new(58., 49., 524., 262.));
    let heading = [1., 0.92, 0.74, 1.];
    let caption = [0.65, 0.78, 0.81, 1.];
    vtext_shadow(hud, c, 78., 67., 1.38, heading, "LIGHTING");
    vtext(hud, c, 330., 71., 0.86, heading, "EFFECTS");
    for (i, (rect, preset)) in presets().enumerate() {
        let action = Action::Preset(preset);
        let active = settings.lighting() == preset;
        let label = format!(
            "[{}]  {}{}",
            i + 1,
            preset.name(),
            if active { "  (ACTIVE)" } else { "" }
        );
        button(
            hud,
            c,
            rect,
            &label,
            hover == Some(action),
            active,
            false,
            0.86,
        );
        let description = match preset {
            Lighting::Classic => "DAYLIGHT AND ORIGINAL BLOCK COLORS",
            Lighting::Enhanced => "DYNAMIC LIGHTING AND CONTACT SHADOWS",
            Lighting::Mellow => "DYNAMIC LIGHTING AND MELLOW BLOOM / COLOR",
        };
        vtext(
            hud,
            c,
            rect.x + 2.,
            rect.y + 33.,
            0.72,
            caption,
            description,
        );
    }
    for (rect, action) in effects() {
        button(
            hud,
            c,
            rect,
            &action.label(settings),
            hover == Some(action),
            false,
            !settings.enhanced_lighting,
            0.84,
        );
    }
    let hint = if settings.enhanced_lighting {
        "F7 IN GAME SWITCHES BETWEEN CLASSIC AND THIS PRESET"
    } else {
        "CHOOSE ENHANCED OR MELLOW DISPLAY TO EDIT EFFECTS"
    };
    vtext(hud, c, 78., 275., 0.74, caption, hint);
    button(
        hud,
        c,
        BACK,
        &Action::Back.label(settings),
        hover == Some(Action::Back),
        false,
        false,
        0.84,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_and_shortcuts_select_the_same_presets_and_back() {
        for size in [(1280, 720), (3440, 1440), (640, 480)] {
            let c = Canvas::new(size);
            let at = |x, y| hit(size, (c.px(x) as f64, c.py(y) as f64));
            for ((rect, preset), code) in
                presets().zip([KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3])
            {
                assert_eq!(
                    at(rect.x + 8., rect.y + 8.),
                    Some((Action::Preset(preset), 1))
                );
                assert_eq!(key(code), Some(Action::Preset(preset)));
            }
            assert_eq!(at(344., 110.), Some((Action::Atmosphere, -1)));
            assert_eq!(at(540., 110.), Some((Action::Atmosphere, 1)));
            assert_eq!(at(344., 127.), None);
            assert_eq!(at(480., 280.), Some((Action::Back, 1)));
            assert_eq!(key(KeyCode::Escape), Some(Action::Back));
        }
    }
}
