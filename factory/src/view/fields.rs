//! Window controls for the continuous-field workstations.
use mc_nature::{AirMode, DAY_CYCLE_SECONDS};
use winit::keyboard::KeyCode;

use super::{Input, Panel};
use crate::canvas::{render_dashboard, screen_to_map_norm};
use crate::workstation::Workbench;

impl Panel for Workbench {
    const TITLE: &'static str =
        "mc-factory | Tab Station | [/] Channel | Arrows Tune | D Diff | Space Play | R Reset";

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        render_dashboard(self, width, height)
    }

    fn tick(&mut self, dt: f32) -> bool {
        if self.playing {
            self.elapsed_seconds += dt * self.time_speed;
        }
        self.playing
    }

    fn input(&mut self, event: Input) -> Result<bool, String> {
        let (code, shift) = match event {
            Input::Key(code, shift) => (code, shift),
            Input::Cursor {
                width,
                height,
                x,
                y,
            } => {
                let Some(norm) = screen_to_map_norm(width, height, x, y) else {
                    return Ok(false);
                };
                self.cursor_norm = norm;
                return Ok(true);
            }
            Input::Scroll(scroll) => {
                let factor = if scroll > 0.0 { 1.0 / 1.25 } else { 1.25 };
                self.domain.half_extent = (self.domain.half_extent * factor).clamp(512.0, 65_536.0);
                return Ok(true);
            }
        };
        let fine = if shift { 0.2 } else { 1.0 };
        let pan = self.domain.half_extent * 0.20;
        match code {
            KeyCode::Tab => {
                let next = self.station.next();
                self.set_station(next);
            }
            KeyCode::BracketLeft => {
                let len = self.channels().len();
                self.channel_index = (self.channel_index + len - 1) % len;
            }
            KeyCode::BracketRight => {
                let len = self.channels().len();
                self.channel_index = (self.channel_index + 1) % len;
            }
            KeyCode::KeyW => {
                self.domain.center_z -= pan;
            }
            KeyCode::KeyS => {
                self.domain.center_z += pan;
            }
            KeyCode::KeyA => {
                self.domain.center_x -= pan;
            }
            KeyCode::KeyD if shift => {
                self.domain.center_x += pan;
            }
            KeyCode::KeyD => {
                self.diff_mode = !self.diff_mode;
                self.status_line = if self.diff_mode {
                    "DELTA MODE ON: SHOWING ACTIVE - BASELINE".into()
                } else {
                    "DELTA MODE OFF: SHOWING ABSOLUTE FIELD".into()
                };
            }
            KeyCode::KeyL => {
                self.domain.center_x += pan;
            }
            KeyCode::Minus => {
                self.domain.half_extent = (self.domain.half_extent * 1.4).min(65_536.0);
            }
            KeyCode::Equal => {
                self.domain.half_extent = (self.domain.half_extent / 1.4).max(512.0);
            }
            KeyCode::ArrowUp => {
                let len = self.station_knobs().len().max(1);
                self.knob_index = (self.knob_index + len - 1) % len;
            }
            KeyCode::ArrowDown => {
                let len = self.station_knobs().len().max(1);
                self.knob_index = (self.knob_index + 1) % len;
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let dir = if code == KeyCode::ArrowRight {
                    1.0
                } else {
                    -1.0
                };
                let knobs = self.station_knobs();
                if !knobs.is_empty() {
                    let knob = knobs[self.knob_index % knobs.len()];
                    let cur = (knob.get)(self);
                    (knob.set)(self, cur + dir * knob.step * fine);
                }
            }
            KeyCode::Space => {
                self.playing = !self.playing;
            }
            KeyCode::Comma => {
                let delta = if shift { DAY_CYCLE_SECONDS } else { 3600.0 };
                self.elapsed_seconds = (self.elapsed_seconds - delta).max(0.0);
            }
            KeyCode::Period => {
                let delta = if shift { DAY_CYCLE_SECONDS } else { 3600.0 };
                self.elapsed_seconds += delta;
            }
            KeyCode::KeyM => {
                let all = AirMode::ALL;
                let pos = all.iter().position(|&m| m == self.air_mode).unwrap_or(0);
                self.air_mode = all[(pos + 1) % all.len()];
            }
            KeyCode::KeyR => {
                self.reset_active();
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
