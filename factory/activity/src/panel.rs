use crate::experiment::{Case, END, OUTER, REMOTE, ROOTS, START, Zone};
use crate::session::Session;
use mc_activity::ChunkPos;
use mc_view::{Input, KeyCode, Panel, canvas::*};
use std::time::Duration;

const UPDATE: [u8; 4] = [28, 112, 95, 255];
const FULL: [u8; 4] = [47, 75, 114, 255];
const WAIT: [u8; 4] = [207, 126, 49, 255];
const PLAYER: [u8; 4] = [255, 224, 114, 255];

impl Panel for Session {
    const TITLE: &'static str = "Activity / Chunk range and furnace steps";

    fn input(&mut self, event: Input) -> Result<bool, String> {
        Ok(match event {
            Input::Key(code, shift) => self.key(code, shift),
            Input::Scroll(d) if d > 0.0 => self.key(KeyCode::ArrowRight, false),
            Input::Scroll(d) if d < 0.0 => self.key(KeyCode::ArrowLeft, false),
            _ => false,
        })
    }

    fn tick(&mut self, dt: f32) -> bool {
        self.play(Duration::from_secs_f32(dt))
    }

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut buf = BG.repeat(w * h);
        let split = w * 3 / 5;
        let bottom = h - 110;
        let title = format!("CHUNK RANGE  /  {}", self.name());
        let status = if self.playing { "PLAY" } else { "PAUSE" };
        let step = format!("{status}   STEP {}", self.step);
        draw_text(&mut buf, w, h, 16, 13, 2, &title, TEXT_MAIN);
        draw_text(&mut buf, w, h, split, 13, 2, &step, TEXT_ACCENT);
        self.map(&mut buf, (w, h), split - 24, bottom);
        self.machines(&mut buf, (w, h), split, bottom);
        self.history(&mut buf, w, h);
        buf
    }
}

impl Session {
    fn map(&self, buf: &mut [u8], (w, h): (usize, usize), width: usize, bottom: usize) {
        let scope = &self.sample().scope;
        let p = scope.inputs.player;
        let r = i32::from(scope.inputs.full_radius);
        // Keep the world grid fixed while the player moves in the trip replay.
        let (left, right, top, base) = match self.record.case {
            Case::Trip => (REMOTE.x - r, OUTER.x + r, -r, r),
            Case::Range(_) => (
                (p.x - r).min(REMOTE.x),
                (p.x + r).max(OUTER.x),
                (p.z - r).min(0),
                (p.z + r).max(0),
            ),
        };
        let cols = (right - left + 3) as usize;
        let rows = (base - top + 3) as usize;
        let height = bottom - 70;
        let size = (width / cols).min(height / rows);
        let x0 = 12 + (width - size * cols) / 2;
        let y0 = 40 + (height - size * rows) / 2;
        fill_rect(buf, w, h, 12, 40, width, height, PANEL_BG);
        for row in 0..rows {
            for col in 0..cols {
                let pos = ChunkPos::new(left - 1 + col as i32, top - 1 + row as i32);
                let x = x0 + col * size;
                let y = y0 + row * size;
                let color = match scope.zone(pos) {
                    Zone::Outside => BG,
                    Zone::Waiting => WAIT,
                    Zone::FullOnly => FULL,
                    Zone::Update => UPDATE,
                };
                fill_rect(buf, w, h, x, y, size - 1, size - 1, color);
                if pos == p {
                    stroke_rect(buf, w, h, x, y, size, size, PLAYER);
                }
                if let Some((name, _)) = ROOTS.iter().find(|(_, root)| *root == pos) {
                    let s = if size >= 20 { 2 } else { 1 };
                    let tx = x + (size - 5 * s) / 2;
                    let ty = y + (size - 7 * s) / 2;
                    draw_text(buf, w, h, tx, ty, s, name, TEXT_MAIN);
                    if pos == REMOTE && scope.inputs.pin {
                        fill_rect(buf, w, h, x + 1, y + size - 2, size - 2, 1, TEXT_ACCENT);
                    }
                }
            }
        }
        for (i, (label, color)) in [
            ("PLAYER", PLAYER),
            ("UPDATE", UPDATE),
            ("FULL ONLY", FULL),
            ("WAIT", WAIT),
            ("B PIN", TEXT_ACCENT),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 14 + i * width / 5;
            fill_rect(buf, w, h, x, bottom - 20, 8, 8, color);
            draw_text(buf, w, h, x + 12, bottom - 20, 1, label, TEXT_DIM);
        }
    }

    fn machines(&self, buf: &mut [u8], (w, h): (usize, usize), x: usize, bottom: usize) {
        let sample = self.sample();
        let scope = &sample.scope;
        let i = scope.inputs;
        let scale = if w >= 1000 && h >= 560 { 2 } else { 1 };
        let dy = (bottom - 40) / 16;
        let mut y = 40 + dy / 2;
        let mut line = |text: &str, color| {
            draw_text(buf, w, h, x, y, scale, text, color);
            y += dy;
        };
        let pin = if i.pin { "ON" } else { "OFF" };
        line(
            &format!("PLAYER ({},{})   PIN B {}", i.player.x, i.player.z, pin),
            PLAYER,
        );
        line(
            &format!("FULL R{}   UPDATE R{}", i.full_radius, i.radius),
            TEXT_DIM,
        );
        line(
            &format!(
                "REQUESTS {}   SELECTED {}",
                scope.full.len(),
                scope.selected.len()
            ),
            TEXT_MAIN,
        );
        for ((name, pos), m) in ROOTS.into_iter().zip(sample.machines) {
            let [sand, fuel, glass] = m.slots();
            let zone = match scope.zone(pos) {
                Zone::Outside => "OUTSIDE",
                Zone::Waiting => "WAIT PAGE",
                Zone::FullOnly => "FULL ONLY",
                Zone::Update => "UPDATE",
            };
            let state = if m.advanced { "STEP" } else { "HOLD" };
            let color = if m.advanced { TEXT_OK } else { TEXT_ACCENT };
            line("", TEXT_DIM);
            line(
                &format!("{name} ({},{})  {zone}  {state}", pos.x, pos.z),
                color,
            );
            line(
                &format!(
                    "TICKS {}  COOK {}  BURN {}",
                    m.ticks,
                    m.furnace.cook(),
                    m.furnace.burn()
                ),
                TEXT_MAIN,
            );
            line(
                &format!("SAND {sand}   LOG {fuel}   GLASS {glass}"),
                TEXT_DIM,
            );
        }
    }

    fn history(&self, buf: &mut [u8], w: usize, h: usize) {
        let x = |step| 34 + usize::from(step - START) * (w - 68) / usize::from(END - START);
        for (i, (name, pos)) in ROOTS.into_iter().enumerate() {
            let y = h - 101 + i * 13;
            draw_text(buf, w, h, 15, y, 1, name, TEXT_MAIN);
            for step in START + 1..=END {
                let sample = self.record.at(step);
                let color = if sample.machines[i].advanced {
                    UPDATE
                } else if sample.scope.zone(pos) == Zone::Waiting {
                    WAIT
                } else {
                    BORDER
                };
                fill_rect(buf, w, h, x(step - 1), y, x(step) - x(step - 1), 8, color);
            }
        }
        fill_rect(buf, w, h, x(self.step) - 1, h - 105, 2, 42, PLAYER);
        for step in (START..=END).step_by(20) {
            draw_text(
                buf,
                w,
                h,
                x(step) - 12,
                h - 58,
                1,
                &step.to_string(),
                TEXT_DIM,
            );
        }
        let keys = "TAB CASE   SPACE PLAY   LEFT/RIGHT SEEK   SHIFT 20 STEPS   HOME/END   P REPLAY   R RESET";
        draw_text(buf, w, h, 15, h - 34, 1, keys, TEXT_DIM);
        let controls = match self.record.case {
            Case::Range(_) => {
                "WASD PLAYER    B PIN    M PAGE READY    [ ] UPDATE RADIUS    -/+ FULL RADIUS"
            }
            Case::Trip => "TRIP   1021 OVERLAP   1041 UNPIN   1061 WAIT FOR B   1081 B READY",
        };
        draw_text(buf, w, h, 15, h - 18, 1, controls, TEXT_ACCENT);
    }
}
