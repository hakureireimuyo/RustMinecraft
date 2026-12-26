use super::*;
use crate::creative::Action as Build;
use winit::event::MouseScrollDelta;

impl App {
    pub(super) fn can_build(&self) -> bool {
        self.frontend.is_none()
            && self.loading.is_none()
            && self.movement.is_some()
            && !self.free.active()
            && !self.menu_open
            && self.console.is_none()
    }
    pub(super) fn build_key(&mut self, key: PhysicalKey) -> bool {
        use KeyCode::*;
        let PhysicalKey::Code(code) = key else {
            return false;
        };
        if code == KeyE || (self.inventory.open && code == Escape) {
            self.inventory.open = !self.inventory.open;
            self.input = InputState::default();
            self.console_message = None;
            if let Some(player) = &mut self.movement {
                player.clear_taps();
            }
            self.set_grab(!self.inventory.open);
            return true;
        }
        let digits = [
            Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        ];
        if let Some(i) = digits.iter().position(|&k| k == code) {
            self.inventory.selected = i;
            return true;
        }
        false
    }
    pub(super) fn scroll_bar(&mut self, delta: MouseScrollDelta) {
        self.wheel += match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / 48.,
        };
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        self.inventory.scroll(steps as i32);
    }
    pub(super) fn build_click(&mut self, button: MouseButton) {
        if self.inventory.open {
            if button == MouseButton::Left
                && let (Some(g), Some(cursor)) = (&self.graphics, self.cursor)
            {
                crate::ui::inventory::click(&mut self.inventory, g.gpu.size(), cursor);
            }
            return;
        }
        let action = match button {
            MouseButton::Left => Build::Remove,
            MouseButton::Right => Build::Place,
            MouseButton::Middle => Build::Pick,
            _ => return,
        };
        let Some(player) = &self.movement else { return };
        if let Err(error) = self.inventory.interact(
            &mut self.world,
            player,
            self.camera.position,
            self.camera.forward(),
            action,
        ) {
            log::warn!("创造模式操作失败: {error}");
            self.console_message = Some(("BLOCK EDIT FAILED - SEE LOG".into(), Instant::now()));
        }
    }
}

#[test]
fn creative_input_is_exclusive_and_resets_on_exit() {
    let mut app = App::new(Launch {
        entry: Entry::World,
        map: Some(MapKind::Superflat),
        height: 512,
        ..Default::default()
    });
    assert!(!app.can_build());
    app.loading = None;
    assert!(app.can_build());
    assert!(app.build_key(PhysicalKey::Code(KeyCode::KeyE)));
    assert!(app.inventory.open);
    assert!(app.build_key(PhysicalKey::Code(KeyCode::Digit9)));
    assert_eq!(app.inventory.selected, 8);
    app.scroll_bar(MouseScrollDelta::LineDelta(0., -1.));
    assert_eq!(app.inventory.selected, 0);
    assert!(app.build_key(PhysicalKey::Code(KeyCode::Escape)));
    assert!(!app.inventory.open && !app.menu_open);
    app.free.toggle(&app.camera);
    assert!(!app.can_build());
    app.free.toggle(&app.camera);
    app.console = Some(String::new());
    assert!(!app.can_build());
    app.console = None;
    app.menu_open = true;
    assert!(!app.can_build());
}
