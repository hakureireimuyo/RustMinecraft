use super::session::Session;
use super::{CASES, CELL, Record, Vector};
use crate::canvas::{
    BG, BORDER, PANEL_BG, TEXT_ACCENT, TEXT_DIM, TEXT_MAIN, TEXT_OK, draw_line, draw_text,
    fill_rect, stroke_rect,
};
use crate::view::{Input, Panel};
use winit::keyboard::KeyCode;

const IMPACT: [u8; 4] = [255, 182, 82, 255];
const GRID: [u8; 4] = [32, 40, 50, 255];
const BAND: [u8; 4] = [41, 86, 95, 255];

impl Panel for Session {
    const TITLE: &'static str =
        "mc-factory | Collision | Tab Case | Space Play | H First hit | P Replay command";

    fn input(&mut self, event: Input) -> Result<bool, String> {
        let (key, shift) = match event {
            Input::Key(key, shift) => (key, shift),
            Input::Scroll(s) => (
                if s > 0.0 {
                    KeyCode::ArrowRight
                } else {
                    KeyCode::ArrowLeft
                },
                false,
            ),
            Input::Cursor { .. } => return Ok(false),
        };
        match key {
            KeyCode::Space => {
                if self.t == 1.0 {
                    self.t = 0.0;
                }
                self.playing = !self.playing;
                return Ok(true);
            }
            KeyCode::KeyP => {
                println!("{}", self.replay());
                return Ok(false);
            }
            KeyCode::KeyR | KeyCode::Tab => {
                if key == KeyCode::Tab {
                    let step = if shift { CASES.len() - 1 } else { 1 };
                    self.case = (self.case + step) % CASES.len();
                }
                self.record = Record::run(CASES[self.case].1)?;
                self.t = 0.0;
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let mut sweep = self.record.sweep;
                let dy = if key == KeyCode::ArrowUp {
                    0.0625
                } else {
                    -0.0625
                };
                sweep.start.y = (sweep.start.y + dy).clamp(-1024.0, 1024.0);
                self.record = Record::run(sweep)?;
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let step = if shift { 1.0 / 256.0 } else { 1.0 / 32.0 };
                let sign = if key == KeyCode::ArrowRight {
                    1.0
                } else {
                    -1.0
                };
                self.t = (self.t + sign * step).clamp(0.0, 1.0);
            }
            KeyCode::KeyH => {
                let Some(hit) = self.record.hit else {
                    return Ok(false);
                };
                self.t = hit.time_of_impact;
            }
            _ => return Ok(false),
        }
        self.playing = false;
        Ok(true)
    }

    fn tick(&mut self, dt: f32) -> bool {
        if !self.playing {
            return false;
        }
        self.t = (self.t + dt / 4.0).min(1.0);
        self.playing = self.t < 1.0;
        true
    }

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width.max(640) as usize, height.max(420) as usize);
        let mut buf = vec![0; w * h * 4];
        let r = &self.record;
        let x = w - (w / 4).clamp(212, 320);
        let bottom = h - 92;
        fill_rect(&mut buf, w, h, 0, 0, w, h, BG);
        draw_text(
            &mut buf,
            w,
            h,
            16,
            14,
            2,
            &format!("01 / SWEEP    {}", self.name()),
            TEXT_MAIN,
        );
        let (tag, color) = if r.agrees() {
            ("AGREE", TEXT_OK)
        } else {
            ("MISMATCH", [255, 100, 92, 255])
        };
        draw_text(&mut buf, w, h, x, 14, 2, tag, color);

        let panel_h = (bottom - 48) / 2;
        for (i, label) in ["FRONT  X / Y", "TOP    X / Z"].iter().enumerate() {
            let top = 40 + i * (panel_h + 8);
            let rect = [12, top, x - 36, panel_h];
            self.projection(&mut buf, (w, h), rect, i + 1);
            draw_text(&mut buf, w, h, 22, top + 10, 1, label, TEXT_DIM);
        }

        fill_rect(&mut buf, w, h, x - 8, 40, w - x - 4, bottom - 40, PANEL_BG);
        let mut y = 52;
        let mut line = |s: &str, color| {
            draw_text(&mut buf, w, h, x + 4, y, 1, s, color);
            y += (panel_h / 9).clamp(14, 24);
        };
        let position = |p: Vector| format!("{:.4}  {:.4}  {:.4}", p.x, p.y, p.z);
        line("PARRY / FIRST CONTACT", IMPACT);
        if let Some(hit) = r.hit {
            line(&format!("T = {:.7}", hit.time_of_impact), TEXT_MAIN);
            line(&position(r.sweep.center(hit.time_of_impact)), TEXT_MAIN);
        } else {
            line("CLEAR", TEXT_MAIN);
            line("", TEXT_MAIN);
        }
        line("", TEXT_MAIN);
        line("REFERENCE / CLOSED INTERVAL", TEXT_DIM);
        line(
            &r.interval
                .map_or_else(|| "CLEAR".into(), |(a, b)| format!("{a:.6}  ->  {b:.6}")),
            TEXT_MAIN,
        );
        line(&format!("ENDS  {} / {}", r.at(0.0), r.at(1.0)), TEXT_DIM);
        line("", TEXT_MAIN);
        line("PROBE / REQUESTED PATH", TEXT_ACCENT);
        line(&format!("T = {:.7}   {}", self.t, r.at(self.t)), TEXT_MAIN);
        line(&position(r.sweep.center(self.t)), TEXT_MAIN);
        line("", TEXT_MAIN);
        line(
            &format!("SIDE  {:.4}    UNITS  BLOCKS", r.sweep.side),
            TEXT_DIM,
        );
        line("START XYZ", TEXT_DIM);
        line(&position(r.sweep.start), TEXT_MAIN);
        line("DELTA XYZ", TEXT_DIM);
        line(&position(r.sweep.delta), TEXT_MAIN);

        let tx = |t: f32| 18 + (t * (w - 36) as f32).round() as usize;
        let bar = bottom + 20;
        fill_rect(&mut buf, w, h, 18, bar, w - 35, 12, BORDER);
        if let Some((a, b)) = r.interval {
            let (lo, hi) = (tx(a as f32), tx(b as f32));
            fill_rect(&mut buf, w, h, lo, bar, hi - lo + 1, 12, BAND);
        }
        for i in 0..=4 {
            let t = i as f32 * 0.25;
            let px = tx(t);
            draw_text(
                &mut buf,
                w,
                h,
                px - 11,
                bar + 22,
                1,
                &format!("{t:.2}"),
                TEXT_DIM,
            );
        }
        if let Some(hit) = r.hit {
            fill_rect(
                &mut buf,
                w,
                h,
                tx(hit.time_of_impact) - 2,
                bar - 6,
                5,
                24,
                IMPACT,
            );
        }
        fill_rect(&mut buf, w, h, tx(self.t) - 1, bar - 2, 3, 16, TEXT_ACCENT);
        draw_text(
            &mut buf,
            w,
            h,
            18,
            h - 23,
            1,
            "TAB CASE    SPACE PLAY    LEFT/RIGHT SEEK    H HIT    UP/DOWN HEIGHT    R RESET    P REPLAY",
            TEXT_DIM,
        );
        buf
    }
}

impl Session {
    fn projection(
        &self,
        buf: &mut [u8],
        (w, h): (usize, usize),
        [x, y, width, height]: [usize; 4],
        axis: usize,
    ) {
        let r = &self.record;
        let s = r.sweep;
        let half = Vector::splat(s.side * 0.5);
        let lo = (s.start.min(s.center(1.0)) - half).min(CELL);
        let hi = (s.start.max(s.center(1.0)) + half).max(CELL + Vector::ONE);
        let span = hi - lo;
        let mid = (lo + hi) * 0.5;
        let scale = ((width - 44) as f32 / span.x).min((height - 44) as f32 / span[axis]);
        let project = |p: Vector| {
            let d = (p - mid) * scale;
            let vertical = if axis == 1 { -d[axis] } else { d[axis] };
            (
                (x as f32 + width as f32 * 0.5 + d.x).round() as usize,
                (y as f32 + height as f32 * 0.5 + vertical).round() as usize,
            )
        };
        fill_rect(buf, w, h, x, y, width, height, PANEL_BG);
        if scale >= 12.0 {
            for i in lo.x.ceil() as i32..=hi.x.floor() as i32 {
                let px = project(Vector::X * i as f32).0;
                fill_rect(buf, w, h, px, y, 1, height, GRID);
            }
            for i in lo[axis].ceil() as i32..=hi[axis].floor() as i32 {
                let py = project(Vector::splat(i as f32)).1;
                fill_rect(buf, w, h, x, py, width, 1, GRID);
            }
        }
        let rect = |a, b| {
            let (ax, ay) = project(a);
            let (bx, by) = project(b);
            (
                ax.min(bx),
                ay.min(by),
                ax.abs_diff(bx) + 1,
                ay.abs_diff(by) + 1,
            )
        };
        if let Some(target) = r.target {
            let (x, y, dx, dy) = rect(target.min, target.max);
            fill_rect(buf, w, h, x, y, dx, dy, BORDER);
            stroke_rect(buf, w, h, x, y, dx, dy, TEXT_DIM);
        }
        let (ax, ay) = project(s.start);
        let (bx, by) = project(s.center(1.0));
        draw_line(buf, w, h, ax, ay, bx, by, TEXT_DIM);
        let mut outline = |t, color| {
            let center = s.center(t);
            let (x, y, dx, dy) = rect(center - half, center + half);
            stroke_rect(buf, w, h, x, y, dx, dy, color);
        };
        outline(0.0, TEXT_DIM);
        outline(1.0, TEXT_DIM);
        if let Some(hit) = r.hit {
            outline(hit.time_of_impact, IMPACT);
        }
        outline(self.t, TEXT_ACCENT);
        let (px, py) = project(s.center(self.t));
        fill_rect(buf, w, h, px - 3, py - 3, 7, 7, TEXT_ACCENT);
    }
}
