//! 高精度科学仪表盘画布：将二维连续场、游标十字线、一维横截面剖面曲线与因果探针读数合成为 RGBA 帧。
//!
//! 离屏 `capture` 与窗口 `view` 共用同一渲染器，确保截图与交互视图逐像素一致且无需外部字体资产。

use crate::workstation::{ColorScale, Workbench};

const BG: [u8; 4] = [16, 20, 26, 255];
const PANEL_BG: [u8; 4] = [22, 27, 35, 255];
const BORDER: [u8; 4] = [56, 68, 84, 255];
const TEXT_MAIN: [u8; 4] = [226, 234, 242, 255];
const TEXT_DIM: [u8; 4] = [148, 164, 182, 255];
const TEXT_ACCENT: [u8; 4] = [104, 214, 255, 255];
const TEXT_OK: [u8; 4] = [102, 232, 148, 255];
const TEXT_ERR: [u8; 4] = [255, 108, 108, 255];
const PROFILE_LINE: [u8; 4] = [110, 224, 255, 255];

pub fn render_dashboard(bench: &Workbench, width: u32, height: u32) -> Vec<u8> {
    let w = width.max(640) as usize;
    let h = height.max(420) as usize;
    let mut pixels = vec![0u8; w * h * 4];
    fill_rect(&mut pixels, w, h, 0, 0, w, h, BG);

    let sidebar_w = (w * 38 / 100).clamp(320, 480);
    let left_w = w.saturating_sub(sidebar_w + 24);
    let profile_h = (h * 20 / 100).clamp(84, 150);
    let map_h = h.saturating_sub(profile_h + 32);
    let map_side = left_w.min(map_h).max(64);
    let map_x = 12;
    let map_y = 12;

    let (grid, scale) = bench.eval_display_grid();
    let stats = grid.stats();

    // 1. 绘制二维空间连续场
    let res = grid.domain.resolution;
    for py in 0..map_side {
        let fy = (py as f32 / (map_side - 1).max(1) as f32) * (res - 1) as f32;
        let iz0 = (fy.floor() as usize).min(res - 1);
        let iz1 = (iz0 + 1).min(res - 1);
        let ty = fy - iz0 as f32;
        for px in 0..map_side {
            let fx = (px as f32 / (map_side - 1).max(1) as f32) * (res - 1) as f32;
            let ix0 = (fx.floor() as usize).min(res - 1);
            let ix1 = (ix0 + 1).min(res - 1);
            let tx = fx - ix0 as f32;

            let v = if matches!(scale, ColorScale::CategoricalBiome) {
                grid.get(fx.round() as usize, fy.round() as usize)
            } else {
                let v00 = grid.get(ix0, iz0);
                let v10 = grid.get(ix1, iz0);
                let v01 = grid.get(ix0, iz1);
                let v11 = grid.get(ix1, iz1);
                let a = v00 + (v10 - v00) * tx;
                let b = v01 + (v11 - v01) * tx;
                a + (b - a) * ty
            };
            let color = map_color(v, scale);
            put_pixel(&mut pixels, w, h, map_x + px, map_y + py, color);
        }
    }
    stroke_rect(&mut pixels, w, h, map_x, map_y, map_side, map_side, BORDER);

    // 游标十字准星
    let cx_px = map_x + ((bench.cursor_norm.0.clamp(0.0, 1.0) * (map_side - 1) as f32) as usize);
    let cz_px = map_y + ((bench.cursor_norm.1.clamp(0.0, 1.0) * (map_side - 1) as f32) as usize);
    for px in map_x..map_x + map_side {
        if (px as isize - cx_px as isize).unsigned_abs() > 3 {
            blend_crosshair(&mut pixels, w, h, px, cz_px);
        }
    }
    for py in map_y..map_y + map_side {
        if (py as isize - cz_px as isize).unsigned_abs() > 3 {
            blend_crosshair(&mut pixels, w, h, cx_px, py);
        }
    }

    // 2. 绘制穿过游标行的东西向一维横截面剖面仪
    let prof_x = map_x;
    let prof_y = map_y + map_side + 10;
    let prof_w = map_side;
    let prof_h = h.saturating_sub(prof_y + 10).max(48);
    fill_rect(&mut pixels, w, h, prof_x, prof_y, prof_w, prof_h, PANEL_BG);
    stroke_rect(&mut pixels, w, h, prof_x, prof_y, prof_w, prof_h, BORDER);

    let row_idx =
        ((bench.cursor_norm.1.clamp(0.0, 1.0) * (res - 1) as f32).round() as usize).min(res - 1);
    let profile = grid.row_profile(row_idx);
    let (scale_lo, scale_hi) = scale.range_f32();
    let plot_lo = stats.min.min(scale_lo);
    let plot_hi = stats.max.max(scale_hi).max(plot_lo + 1e-4);

    if plot_lo < 0.0 && plot_hi > 0.0 {
        let zero_t = (0.0 - plot_lo) / (plot_hi - plot_lo);
        let zy = prof_y + prof_h - 6 - ((zero_t * (prof_h.saturating_sub(16)) as f32) as usize);
        fill_rect(
            &mut pixels,
            w,
            h,
            prof_x + 1,
            zy,
            prof_w.saturating_sub(2),
            1,
            BORDER,
        );
    }

    let mut prev_pt: Option<(usize, usize)> = None;
    for px in 2..prof_w.saturating_sub(2) {
        let idx = px * (profile.len() - 1) / prof_w.max(1);
        let v = profile[idx].1;
        let norm = ((v - plot_lo) / (plot_hi - plot_lo)).clamp(0.0, 1.0);
        let py = prof_y + prof_h - 6 - ((norm * (prof_h.saturating_sub(18)) as f32) as usize);
        if let Some((ox, oy)) = prev_pt {
            draw_line(&mut pixels, w, h, ox, oy, prof_x + px, py, PROFILE_LINE);
        }
        prev_pt = Some((prof_x + px, py));
    }
    fill_rect(
        &mut pixels,
        w,
        h,
        cx_px,
        prof_y + 2,
        1,
        prof_h.saturating_sub(4),
        TEXT_ACCENT,
    );
    draw_text(
        &mut pixels,
        w,
        h,
        prof_x + 6,
        prof_y + 4,
        1,
        &format!(
            "E-W TRANSECT  MIN {:+.3}  P50 {:+.3}  MAX {:+.3}",
            stats.min, stats.p50, stats.max
        ),
        TEXT_DIM,
    );

    // 3. 右侧母机精密读数与参数调校面板
    let side_x = map_x + map_side + 12;
    let side_w = w.saturating_sub(side_x + 10);
    let side_h = h.saturating_sub(22);
    fill_rect(&mut pixels, w, h, side_x, 12, side_w, side_h, PANEL_BG);
    stroke_rect(&mut pixels, w, h, side_x, 12, side_w, side_h, BORDER);

    let mut ty = 20usize;
    let tx = side_x + 10;
    let contract_ok = bench.contract_status();
    draw_text(
        &mut pixels,
        w,
        h,
        tx,
        ty,
        1,
        &format!(
            "MC-FACTORY | STATION {} | F#{} D#{}",
            bench.station.name().to_uppercase(),
            bench.foundation_rev,
            bench.dynamic_rev
        ),
        TEXT_ACCENT,
    );
    ty += 12;

    match &contract_ok {
        Ok(()) => draw_text(
            &mut pixels,
            w,
            h,
            tx,
            ty,
            1,
            "SOCKET CONTRACT: PASS",
            TEXT_OK,
        ),
        Err(e) => draw_text(
            &mut pixels,
            w,
            h,
            tx,
            ty,
            1,
            &format!("CONTRACT FAIL: {}", ascii_clean(e)),
            TEXT_ERR,
        ),
    }
    ty += 12;

    let ch_tag = if bench.diff_mode {
        format!(
            "CHANNEL {} [DELTA ACTIVE-BASE]",
            bench.current_channel().name().to_uppercase()
        )
    } else {
        format!("CHANNEL {}", bench.current_channel().name().to_uppercase())
    };
    draw_text(&mut pixels, w, h, tx, ty, 1, &ch_tag, TEXT_MAIN);
    ty += 12;

    draw_text(
        &mut pixels,
        w,
        h,
        tx,
        ty,
        1,
        &format!(
            "DOMAIN ({:+.0},{:+.0}) +- {:.0}M  STEP {:.0}M",
            bench.domain.center_x,
            bench.domain.center_z,
            bench.domain.half_extent,
            bench.domain.step()
        ),
        TEXT_DIM,
    );
    ty += 14;

    let (wx, wz) = bench.cursor_world();
    for line in bench.probe_lines(wx, wz) {
        if ty + 120 >= h {
            break;
        }
        draw_text(&mut pixels, w, h, tx, ty, 1, &line, TEXT_MAIN);
        ty += 10;
    }

    ty += 6;
    draw_text(
        &mut pixels,
        w,
        h,
        tx,
        ty,
        1,
        "--- TUNABLE PART KNOBS (UP/DN L/R) ---",
        TEXT_ACCENT,
    );
    ty += 11;

    let knobs = bench.station_knobs();
    let active_idx = bench.knob_index % knobs.len().max(1);
    let window_start = active_idx.saturating_sub(4);
    for (offset, knob) in knobs.iter().skip(window_start).take(10).enumerate() {
        if ty + 28 >= h {
            break;
        }
        let idx = window_start + offset;
        let val = (knob.get)(bench);
        let marker = if idx == active_idx { ">" } else { " " };
        let color = if idx == active_idx {
            TEXT_ACCENT
        } else {
            TEXT_DIM
        };
        draw_text(
            &mut pixels,
            w,
            h,
            tx,
            ty,
            1,
            &format!("{marker} {:24} {:+.4}", knob.key.to_uppercase(), val),
            color,
        );
        ty += 10;
    }

    draw_text(
        &mut pixels,
        w,
        h,
        tx,
        h.saturating_sub(22),
        1,
        &ascii_clean(&bench.status_line),
        TEXT_OK,
    );

    pixels
}

/// 将屏幕像素位置转换为地图区域归一化游标 `(0..1, 0..1)`。
pub fn screen_to_map_norm(width: u32, height: u32, x: f32, y: f32) -> Option<(f32, f32)> {
    let w = width.max(640) as usize;
    let h = height.max(420) as usize;
    let sidebar_w = (w * 38 / 100).clamp(320, 480);
    let left_w = w.saturating_sub(sidebar_w + 24);
    let profile_h = (h * 20 / 100).clamp(84, 150);
    let map_h = h.saturating_sub(profile_h + 32);
    let map_side = left_w.min(map_h).max(64) as f32;
    let lx = x - 12.0;
    let ly = y - 12.0;
    if lx >= 0.0 && ly >= 0.0 && lx <= map_side && ly <= map_side {
        Some((
            (lx / map_side).clamp(0.0, 1.0),
            (ly / map_side).clamp(0.0, 1.0),
        ))
    } else {
        None
    }
}

fn map_color(v: f32, scale: ColorScale) -> [u8; 4] {
    if !v.is_finite() {
        return [255, 0, 255, 255];
    }
    match scale {
        ColorScale::CategoricalBiome => {
            const PALETTE: [[u8; 3]; 9] = [
                [112, 184, 88],  // Plains
                [226, 194, 118], // Desert
                [136, 168, 156], // Karst
                [228, 238, 248], // Alpine
                [88, 72, 82],    // Volcanic
                [186, 172, 92],  // Steppe
                [46, 124, 64],   // Forest
                [64, 128, 118],  // Marsh
                [192, 110, 74],  // Badlands
            ];
            let idx = (v.round() as usize).min(PALETTE.len() - 1);
            let [r, g, b] = PALETTE[idx];
            [r, g, b, 255]
        }
        ColorScale::Diverging(lim) => {
            let max = (lim as f32 / 100.0).max(1e-4);
            let t = (v / max).clamp(-1.0, 1.0);
            if t < 0.0 {
                let a = -t;
                lerp_rgb([230, 234, 238], [32, 92, 208], a)
            } else {
                lerp_rgb([230, 234, 238], [216, 68, 48], t)
            }
        }
        ColorScale::Sequential(lo, hi) => {
            let lo_f = lo as f32 / 100.0;
            let hi_f = (hi as f32 / 100.0).max(lo_f + 1e-4);
            let t = ((v - lo_f) / (hi_f - lo_f)).clamp(0.0, 1.0);
            const STOPS: [[u8; 3]; 5] = [
                [20, 34, 76],
                [32, 116, 158],
                [66, 176, 118],
                [214, 198, 78],
                [246, 122, 54],
            ];
            let scaled = t * (STOPS.len() - 1) as f32;
            let i = (scaled.floor() as usize).min(STOPS.len() - 2);
            lerp_rgb(STOPS[i], STOPS[i + 1], scaled - i as f32)
        }
    }
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 4] {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), 255]
}

#[inline]
fn put_pixel(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize, c: [u8; 4]) {
    if x < w && y < h {
        let i = (y * w + x) * 4;
        buf[i..i + 4].copy_from_slice(&c);
    }
}

fn blend_crosshair(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize) {
    if x < w && y < h {
        let i = (y * w + x) * 4;
        buf[i] = buf[i].saturating_add(90);
        buf[i + 1] = buf[i + 1].saturating_add(90);
        buf[i + 2] = buf[i + 2].saturating_add(90);
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    c: [u8; 4],
) {
    for py in y..(y + rh).min(h) {
        for px in x..(x + rw).min(w) {
            put_pixel(buf, w, h, px, py, c);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_rect(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    c: [u8; 4],
) {
    if rw == 0 || rh == 0 {
        return;
    }
    fill_rect(buf, w, h, x, y, rw, 1, c);
    fill_rect(buf, w, h, x, y + rh - 1, rw, 1, c);
    fill_rect(buf, w, h, x, y, 1, rh, c);
    fill_rect(buf, w, h, x + rw - 1, y, 1, rh, c);
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    c: [u8; 4],
) {
    let (mut x0, mut y0) = (x0 as isize, y0 as isize);
    let (x1, y1) = (x1 as isize, y1 as isize);
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x0 >= 0 && y0 >= 0 {
            put_pixel(buf, w, h, x0 as usize, y0 as usize, c);
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn ascii_clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_ascii_uppercase()
            } else {
                '?'
            }
        })
        .take(44)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    scale: usize,
    text: &str,
    c: [u8; 4],
) {
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    fill_rect(buf, w, h, cx + rx * scale, y + ry * scale, scale, scale, c);
                }
            }
        }
        cx += 6 * scale;
        if cx + 6 * scale >= w {
            break;
        }
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01111, 0b10000, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00110,
        ],
        ',' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00010, 0b00100,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        '|' => [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '[' => [
            0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
        ],
        ']' => [
            0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
        ],
        '<' => [
            0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
        ],
        '>' => [
            0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
        ],
        '=' => [
            0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000,
        ],
        '_' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111,
        ],
        '#' => [
            0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000,
        ],
        '%' => [
            0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011,
        ],
        '?' => [
            0b01110, 0b10001, 0b00010, 0b00100, 0b00100, 0b00000, 0b00100,
        ],
        _ => [0; 7],
    }
}
