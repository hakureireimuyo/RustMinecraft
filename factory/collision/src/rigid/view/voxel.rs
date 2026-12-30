use super::{Color, IMPULSE, Session, TEXT_ACCENT, TEXT_OK, Vector, Viewport, geometry};
use crate::rigid::{session::Camera, voxel::RADIUS};
use mc_content::block::{GRASS, STONE_SLAB};

pub(super) const WARNING: Color = [255, 113, 99, 255];

pub(super) fn status(session: &Session) -> (&'static str, Color) {
    let r = &session.record;
    let frame = &r.frames[session.step];
    if session.step + 1 == r.frames.len() && r.voxel.as_ref().unwrap().missing.is_some() {
        ("NOT READY", WARNING)
    } else if !frame.contacts.is_empty() {
        ("IMPACT", IMPULSE)
    } else if r.first_impulse().is_some_and(|step| step < session.step) {
        ("REBOUND", IMPULSE)
    } else if frame.states[0].com.x - RADIUS > 1.0 {
        ("PASSED", TEXT_OK)
    } else if frame.states[0].com.x + RADIUS >= 0.0 {
        ("AT GATE", TEXT_ACCENT)
    } else {
        ("APPROACH", TEXT_ACCENT)
    }
}

pub(super) fn profile_camera(width: usize, height: usize) -> Camera {
    Camera {
        yaw: 0.0,
        pitch: 0.0,
        span: (10.0 * height as f32 / width as f32).max(4.0),
        target: Vector::new(0.0, 17.0, 0.5),
    }
}

pub(super) fn draw(view: &mut Viewport, session: &Session, profile: bool) {
    let r = &session.record;
    let history = &r.frames[..=session.step];
    let hit = history.iter().find_map(|f| f.contacts.first());
    for (id, part) in r.parts.iter().enumerate() {
        if let Some(v) = part.voxel {
            if profile && v.cell[2] != 0 {
                continue;
            }
            let tint = if hit.is_some_and(|c| c.from == id) {
                [255, 177, 67]
            } else {
                match v.state.block() {
                    GRASS => [92, 156, 107],
                    STONE_SLAB => [141, 163, 182],
                    _ => [111, 134, 156],
                }
            };
            geometry(view, part, part.local, Some(tint));
        } else if let Some(body) = part.body {
            geometry(
                view,
                part,
                r.frames[session.step].states[body].pose * part.local,
                None,
            );
        }
    }
    for pair in history.windows(2) {
        let a = &pair[0].states[0];
        let b = &pair[1].states[0];
        let color = if b.v.x < 0.0 { IMPULSE } else { TEXT_ACCENT };
        view.line(view.project(a.com), view.project(b.com), color, false);
    }
    // Mark only the first required unknown cell, never a solid substitute for it.
    if let Some(cell) = r.voxel.as_ref().unwrap().missing {
        let p = Vector::from_array(cell.map(|v| v as f32));
        for axis in 0..3 {
            let [u, v, w] = [axis, (axis + 1) % 3, (axis + 2) % 3].map(|i| Vector::AXES[i]);
            for offset in [Vector::ZERO, v, w, v + w] {
                view.line(
                    view.project(p + offset),
                    view.project(p + offset + u),
                    WARNING,
                    true,
                );
            }
        }
    }
}
