mod voxel;

use super::{
    HZ, Part, Pose, Vector,
    session::{Camera, Session},
};
use view::canvas::{
    BG, BORDER, PANEL_BG, TEXT_ACCENT, TEXT_DIM, TEXT_MAIN, TEXT_OK, draw_text, fill_rect,
};
use view::raster::{Projection, Viewport};

type Color = [u8; 4];
const AXES: [Color; 3] = [
    [255, 105, 109, 255],
    [121, 227, 125, 255],
    [111, 157, 255, 255],
];
const VELOCITY: Color = [92, 248, 226, 255];
const SPIN: Color = [255, 142, 210, 255];
const IMPULSE: Color = [255, 182, 65, 255];

fn projection(camera: Camera) -> Projection<Vector> {
    Projection {
        target: camera.target,
        basis: camera.basis(),
        span: camera.span,
    }
}

fn geometry(view: &mut Viewport, part: &Part, pose: Pose, tint: Option<[u8; 3]>) {
    let (vertices, indices, color) = if let Some(ball) = part.shape.as_ball() {
        let (v, i) = ball.to_trimesh(32, 16);
        (v, i, [232, 143, 80])
    } else {
        let (v, i) = part
            .shape
            .as_cuboid()
            .expect("rigid fixture shape")
            .to_trimesh();
        (
            v,
            i,
            if part.body.is_some() {
                [63, 148, 194]
            } else {
                [87, 105, 124]
            },
        )
    };
    let points: Vec<_> = vertices.iter().map(|&p| view.project(pose * p)).collect();
    let light = Vector::new(-0.45, 0.8, 0.4).normalize();
    for tri in indices {
        let [a, b, c] = tri.map(|i| vertices[i as usize]);
        let n = pose.rotation * (b - a).cross(c - a).normalize_or_zero();
        let shade = 0.55 + 0.55 * n.dot(light).max(0.0);
        let [r, g, b] = tint.unwrap_or(color).map(|v| (v as f32 * shade) as u8);
        view.triangle(tri.map(|i| points[i as usize]), [r, g, b, 255]);
    }
    if part.shape.as_cuboid().is_some() {
        let edge = if tint.is_some() {
            [49, 68, 78, 255]
        } else {
            [133, 172, 197, 255]
        };
        for (i, a) in vertices.iter().enumerate() {
            for (j, b) in vertices.iter().enumerate().take(i) {
                if (0..3).filter(|&axis| a[axis] != b[axis]).count() == 1 {
                    view.line(points[i], points[j], edge, false);
                }
            }
        }
    }
}

fn grid(view: &mut Viewport, plane: f32) {
    for i in -10..=10 {
        let color = if i == 0 { BORDER } else { [35, 46, 59, 255] };
        for (along, across) in [(Vector::X, Vector::Z), (Vector::Z, Vector::X)] {
            let center = Vector::Y * plane + across * i as f32;
            view.line(
                view.project(center - 10.0 * along),
                view.project(center + 10.0 * along),
                color,
                false,
            );
        }
    }
}

fn scene(view: &mut Viewport, session: &Session) {
    let r = &session.record;
    let frame = &r.frames[session.step];
    if r.voxel.is_some() {
        voxel::draw(view, session, false);
    } else {
        grid(view, if r.gravity == Vector::ZERO { -1.5 } else { 0.0 });
        for part in &r.parts {
            let world = part
                .body
                .map_or(part.local, |i| frame.states[i].pose * part.local);
            geometry(view, part, world, None);
        }
    }
    for s in &frame.states {
        view.arrow(s.com, (s.v * 0.65).clamp_length_max(1.6), VELOCITY);
        view.arrow(s.com, (s.spin * 0.8).clamp_length_max(1.6), SPIN);
        for (axis, color) in [Vector::X, Vector::Y, Vector::Z].into_iter().zip(AXES) {
            let tip = s.com + s.pose.rotation * axis * 0.48;
            view.line(view.project(s.com), view.project(tip), color, true);
            view.marker(tip, 2, color);
        }
        view.marker(s.com, 5, BG);
        view.marker(s.com, 3, TEXT_MAIN);
    }
    for c in &frame.contacts {
        view.arrow(c.point, c.normal * 0.8, IMPULSE);
        view.marker(c.point, 6, BG);
        view.marker(c.point, 4, IMPULSE);
    }
}

fn triple(v: Vector) -> String {
    format!("{:6.2} {:6.2} {:6.2}", v.x, v.y, v.z)
}

pub(super) fn draw(session: &Session, w: usize, h: usize) -> Vec<u8> {
    let mut buf = vec![0; w * h * 4];
    let r = &session.record;
    let frame = &r.frames[session.step];
    let end = r.frames.len() - 1;
    let left = w - (w / 4).clamp(228, 320);
    let top = 44;
    let bottom = h - 86;
    fill_rect(&mut buf, w, h, 0, 0, w, h, BG);
    fill_rect(&mut buf, w, h, left, top, w - left, bottom - top, PANEL_BG);
    scene(
        &mut Viewport::new(
            &mut buf,
            w,
            top,
            left,
            bottom - top,
            projection(session.camera),
        ),
        session,
    );

    let mut text =
        |x, y, scale, label: &str, color| draw_text(&mut buf, w, h, x, y, scale, label, color);
    text(
        16,
        14,
        2,
        &format!(
            "{}    {}",
            if r.voxel.is_some() {
                "03 / VOXEL"
            } else {
                "02 / RIGID"
            },
            session.name()
        ),
        TEXT_MAIN,
    );
    let mode = match session.direction {
        1 => "PLAY",
        -1 => "REVERSE",
        _ => "PAUSE",
    };
    text(
        left + 14,
        17,
        1,
        &format!("{mode}  {}X   {HZ} HZ", session.speed),
        TEXT_ACCENT,
    );
    let cam = session.camera;
    text(
        16,
        top + 10,
        1,
        &format!(
            "ORBIT {:.0} / {:.0}   SPAN {:.2}",
            cam.yaw, cam.pitch, cam.span
        ),
        TEXT_DIM,
    );
    let x = left + 14;
    let line = ((bottom - top - 24) / 19).clamp(13, 23);
    let mut y = top + 12;
    for s in &frame.states {
        text(
            x,
            y,
            1,
            &format!(
                "{}   {:.2} KG   {}",
                s.name,
                s.mass,
                if s.sleeping { "SLEEP" } else { "ACTIVE" }
            ),
            TEXT_ACCENT,
        );
        let q = s.pose.rotation;
        for (label, value, color) in [
            ("COM", triple(s.com), TEXT_MAIN),
            ("V  ", triple(s.v), VELOCITY),
            ("W  ", triple(s.w), TEXT_DIM),
            ("L  ", triple(s.spin), SPIN),
            (
                "Q  ",
                format!("{:.3} {:.3} {:.3} {:.3}", q.x, q.y, q.z, q.w),
                TEXT_MAIN,
            ),
        ] {
            y += line;
            text(x, y, 1, &format!("{label} {value}"), color);
        }
        y += line * 2;
    }
    text(
        x,
        y,
        1,
        &format!(
            "CONTACTS {}   JN {:.4}",
            frame.contacts.len(),
            frame.impulse()
        ),
        IMPULSE,
    );
    if let Some(c) = frame.contacts.first() {
        let pair = if let Some(v) = r.parts[c.from].voxel
            && r.voxel.is_some()
        {
            format!("{:?} #{} > {}", v.cell, v.index, r.parts[c.to].name)
        } else {
            format!("{} > {}", r.parts[c.from].name, r.parts[c.to].name)
        };
        text(x, y + line, 1, &pair, TEXT_MAIN);
        text(
            x,
            y + 2 * line,
            1,
            &format!("PT  {}", triple(c.point)),
            TEXT_DIM,
        );
        text(
            x,
            y + 3 * line,
            1,
            &format!("N   {}", triple(c.normal)),
            IMPULSE,
        );
    } else {
        text(
            x,
            y + line,
            1,
            &format!(
                "FIRST IMPULSE  {}",
                r.first_impulse()
                    .map_or_else(|| "NONE".into(), |i| i.to_string())
            ),
            TEXT_DIM,
        );
    }
    if let Some(trace) = &r.voxel {
        let (status, color) = voxel::status(session);
        text(
            x,
            y + 5 * line,
            1,
            &format!("CELL {:?}   {}", super::voxel::TARGET, status),
            color,
        );
        text(
            x,
            y + 6 * line,
            1,
            &format!("STATE  {}", trace.target.map_or("UNKNOWN", |s| s.key())),
            TEXT_MAIN,
        );
        if let Some(cell) = trace.missing {
            if let Some(s) = super::voxel::section(cell) {
                text(
                    x,
                    y + 7 * line,
                    1,
                    &format!("SECTION [{},{},{}]   WAIT {}", s.x, s.y, s.z, end + 1),
                    voxel::WARNING,
                );
            }
        } else if let Some((step, depth)) = r.voxel_peak()
            && step <= session.step
        {
            let (label, color) = if depth > super::VOXEL_DEPTH_BUDGET {
                ("LIMIT", voxel::WARNING)
            } else {
                ("OK", TEXT_OK)
            };
            text(
                x,
                y + 7 * line,
                1,
                &format!("PEAK DEPTH {depth:.8}   {label}"),
                color,
            );
        }
        text(x, y + 9 * line, 1, "SIDE VIEW  /  Z ROW 0", TEXT_ACCENT);
    }
    for (i, (axis, color)) in ["X", "Y", "Z"].into_iter().zip(AXES).enumerate() {
        text(16 + i * 12, bottom - 18, 1, axis, color);
    }
    text(62, bottom - 18, 1, "LOCAL", TEXT_DIM);
    text(112, bottom - 18, 1, "V VELOCITY", VELOCITY);
    text(192, bottom - 18, 1, "L SPIN", SPIN);
    text(251, bottom - 18, 1, "JN NORMAL IMPULSE", IMPULSE);
    text(
        16,
        bottom + 12,
        1,
        &format!(
            "STEP {:03}/{end}    {:.3} S",
            session.step,
            session.step as f32 / HZ as f32
        ),
        TEXT_OK,
    );
    text(
        16,
        bottom + 42,
        1,
        "SPACE PLAY   SHIFT+SPACE REVERSE   LEFT/RIGHT STEP   UP/DOWN SPEED   H FIRST IMPULSE",
        TEXT_MAIN,
    );
    text(
        16,
        bottom + 61,
        1,
        "DRAG ORBIT   WHEEL ZOOM   WASD QE MOVE   F FOCUS   TAB CASE   R RESET   P REPLAY",
        TEXT_DIM,
    );
    if r.voxel.is_some() {
        let top = y + 10 * line;
        let width = w - x - 14;
        let height = (width * 4 / 10).min(bottom - top - 6);
        let mut profile = Viewport::new(
            &mut buf[4 * x..],
            w,
            top,
            width,
            height,
            projection(voxel::profile_camera(width, height)),
        );
        voxel::draw(&mut profile, session, true);
    }
    let pos = |step| 190 + (w - 210) * step / end.max(1);
    fill_rect(&mut buf, w, h, pos(0), bottom + 14, w - 210, 3, BORDER);
    for (i, f) in r.frames.iter().enumerate() {
        if !f.contacts.is_empty() {
            fill_rect(&mut buf, w, h, pos(i), bottom + 10, 2, 11, IMPULSE);
        }
    }
    fill_rect(
        &mut buf,
        w,
        h,
        pos(session.step) - 1,
        bottom + 7,
        3,
        17,
        TEXT_MAIN,
    );
    buf
}
