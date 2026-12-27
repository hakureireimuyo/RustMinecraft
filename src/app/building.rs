use super::*;
use crate::creative::{Action as Build, Panel};
use crate::world::block::{self, EntityKind};
use winit::event::MouseScrollDelta;

impl App {
    fn change_panel(&mut self, panel: Panel) {
        self.inventory.panel = panel;
        self.input = InputState::default();
        self.console_message = None;
        self.movement.clear_taps();
        self.set_grab(!self.inventory.open());
    }

    pub(super) fn update_machines(&mut self, elapsed: Duration) {
        if self.frontend.is_some() || self.loading.is_some() || self.menu_open || self.free.active()
        {
            return;
        }
        if let Panel::Furnace(cell) = self.inventory.panel
            && self.world.furnace(cell).is_err()
        {
            self.change_panel(Panel::Closed);
        }
        if let Err(error) = self.world.advance_simulation(elapsed) {
            self.world.storage_error = Some(format!("模拟步提交失败: {error}"));
        }
    }

    pub(super) fn bag_text(&self) -> String {
        let bag = self.world.bag();
        let mut items = Vec::new();
        for (i, slot) in bag.slots().iter().enumerate() {
            if let Some(stack) = slot {
                items.push(format!(
                    "{} {} X{}",
                    i + 1,
                    stack.item().name().to_ascii_uppercase(),
                    stack.count()
                ));
            }
        }
        if items.is_empty() {
            return "BAG EMPTY   /GIVE SAND 2   /GIVE JUNGLE_LOG 1".into();
        }
        items
            .chunks(3)
            .map(|row| row.join("   "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn item_error(error: Box<dyn std::error::Error>) -> String {
        log::warn!("物品操作失败: {error}");
        let text = error.to_string();
        if text.is_ascii() && text.len() <= 64 {
            text
        } else {
            "ITEM TRANSFER FAILED - SEE LOG".into()
        }
    }

    pub(super) fn can_build(&self) -> bool {
        self.frontend.is_none()
            && self.loading.is_none()
            && !self.free.active()
            && !self.menu_open
            && self.console.is_none()
    }
    pub(super) fn build_key(&mut self, key: PhysicalKey) -> bool {
        use KeyCode::*;
        let PhysicalKey::Code(code) = key else {
            return false;
        };
        if code == KeyE || (self.inventory.open() && code == Escape) {
            self.change_panel(if self.inventory.open() {
                Panel::Closed
            } else {
                Panel::Creative
            });
            return true;
        }
        if matches!(self.inventory.panel, Panel::Furnace(_)) {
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
        if matches!(self.inventory.panel, Panel::Furnace(_)) {
            return;
        }
        self.wheel += match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / 48.,
        };
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        self.inventory.scroll(steps as i32);
    }
    pub(super) fn build_click(&mut self, button: MouseButton) {
        if let Panel::Furnace(cell) = self.inventory.panel {
            if matches!(button, MouseButton::Left | MouseButton::Right)
                && let (Some(g), Some(cursor)) = (&self.graphics, self.cursor)
            {
                self.furnace_click(cell, g.gpu.size(), cursor, button == MouseButton::Right);
            }
            return;
        }
        if self.inventory.open() {
            if button == MouseButton::Left
                && let (Some(g), Some(cursor)) = (&self.graphics, self.cursor)
            {
                crate::ui::inventory::click(&mut self.inventory, g.gpu.size(), cursor);
            }
            return;
        }
        if button == MouseButton::Right
            && !self.input.is_held(KeyCode::ShiftLeft)
            && !self.input.is_held(KeyCode::ShiftRight)
            && let Some(hit) = self.world.target(
                self.camera.position,
                self.camera.forward(),
                self.inventory.held().block() == block::WATER,
            )
            && hit.object.state.definition().entity == Some(EntityKind::Furnace)
        {
            if self.world.furnace(hit.object.root).is_ok() {
                self.change_panel(Panel::Furnace(hit.object.root));
            }
            return;
        }
        let action = match button {
            MouseButton::Left => Build::Remove,
            MouseButton::Right => Build::Place,
            MouseButton::Middle => Build::Pick,
            _ => return,
        };
        let player = &self.movement;
        if let Err(error) = self.inventory.interact(
            &mut self.world,
            player,
            self.camera.position,
            self.camera.forward(),
            action,
        ) {
            log::warn!("创造模式操作失败: {error}");
            let message = if error.to_string() == "BAG FULL" {
                "BAG FULL - FREE A SLOT BEFORE BREAKING FURNACE"
            } else {
                "BLOCK EDIT FAILED - SEE LOG"
            };
            self.console_message = Some((message.into(), Instant::now()));
        }
    }

    pub(super) fn furnace_click(
        &mut self,
        cell: mc_simulation::Cell,
        screen: (u32, u32),
        cursor: (f64, f64),
        whole: bool,
    ) {
        let Ok(furnace) = self.world.furnace(cell) else {
            self.change_panel(Panel::Closed);
            return;
        };
        if let Some(action) =
            crate::ui::inventory::furnace::click(screen, cursor, self.world.bag(), furnace, whole)
        {
            self.console_message = self
                .world
                .transfer(cell, action)
                .err()
                .map(|e| (Self::item_error(e), Instant::now()));
        }
    }
}

#[test]
fn creative_input_is_exclusive_and_resets_on_exit() {
    let mut app = App::new(Launch {
        entry: Entry::World,
        map: MapKind::Superflat,
        height: 512,
        ..Default::default()
    });
    assert!(!app.can_build());
    app.loading = None;
    assert!(app.can_build());
    assert!(app.build_key(PhysicalKey::Code(KeyCode::KeyE)));
    assert!(app.inventory.open());
    assert!(app.build_key(PhysicalKey::Code(KeyCode::Digit9)));
    assert_eq!(app.inventory.selected, 8);
    app.scroll_bar(MouseScrollDelta::LineDelta(0., -1.));
    assert_eq!(app.inventory.selected, 0);
    assert!(app.build_key(PhysicalKey::Code(KeyCode::Escape)));
    assert!(!app.inventory.open() && !app.menu_open);
    app.free.toggle(&app.camera);
    assert!(!app.can_build());
    app.free.toggle(&app.camera);
    app.console = Some(String::new());
    assert!(!app.can_build());
    app.console = None;
    app.menu_open = true;
    assert!(!app.can_build());
}
