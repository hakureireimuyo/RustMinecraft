use super::{HZ, Record, Vector};

const G: f32 = 9.81;

fn first_support(r: &Record) -> Result<usize, String> {
    let step = r.first_impulse().ok_or("未测到地面冲量")?;
    for c in &r.frames[step].contacts {
        if r.parts[c.from].name != "floor" || c.normal.y < 0.99 {
            return Err(format!("step={step} 地面冲量应向上: {c:?}"));
        }
    }
    Ok(step)
}

// Test a sustained interval, not a single frame at the apex of a bounce.
fn at_rest(r: &Record, height: f32) -> Result<(), String> {
    let last = &r.last().states[0];
    for (step, frame) in r.frames.iter().enumerate().skip(r.frames.len() - HZ / 2) {
        let s = &frame.states[0];
        if (s.com.y - height).abs() > 0.01
            || s.com.distance(last.com) > 0.01
            || s.v.length() > 0.02
            || s.w.length() > 0.02
        {
            return Err(format!(
                "step={step} 未在高度 {height} 落稳: com={} v={} w={}",
                s.com, s.v, s.w
            ));
        }
    }
    Ok(())
}

pub(super) fn drop_ball(r: &Record, restitution: f32) -> Result<String, String> {
    let step = first_support(r)?;
    let dt = 1.0 / HZ as f32;
    let t_hit = (4.0 / G).sqrt();
    if (step as f32 * dt - t_hit).abs() > 2.0 * dt {
        return Err(format!("step={step} 预期落地时刻 {t_hit} s"));
    }
    for i in 1..step {
        let t = i as f32 * dt;
        let s = &r.frames[i].states[0];
        // The discrete position may differ by up to one integration step of gravity.
        if (s.com.y - (2.25 - G * t * t / 2.0)).abs() > G * t * dt || (s.v.y + G * t).abs() > 1e-4 {
            return Err(format!("step={i} 自由落体偏差 y={} vy={}", s.com.y, s.v.y));
        }
    }
    let vy = r.frames[step].states[0].v.y;
    let expected = restitution * G * t_hit;
    if (vy - expected).abs() > 3.0 * G * dt {
        return Err(format!("step={step} 反弹 vy={vy} expected={expected}"));
    }
    if restitution == 0.0 {
        at_rest(r, 0.25)?;
    }
    Ok(format!(
        "impulse_step={step} e={restitution} vy_after={vy:.5} final_y={:.5}",
        r.last().states[0].com.y
    ))
}

pub(super) fn slide(r: &Record, friction: f32) -> Result<String, String> {
    first_support(r)?;
    let last = &r.last().states[0];
    let distance = last.com.x + 1.5;
    let expected = if friction == 0.0 {
        let support: f32 = r.frames.iter().map(|f| f.impulse()).sum();
        if (last.v.x - 3.0).abs() > 1e-4 || (support - 2.0 * G).abs() > 0.05 {
            return Err(format!(
                "无摩擦滑行应保持速度且支撑冲量抵消重力: vx={} sum_Jn={support}",
                last.v.x
            ));
        }
        6.0
    } else {
        at_rest(r, 0.25)?;
        3.0_f32.powi(2) / (2.0 * friction * G)
    };
    // One step's initial travel is the distance budget for the discrete stop.
    if (distance - expected).abs() > 3.0 / HZ as f32 {
        return Err(format!("滑动距离 dx={distance} expected={expected}"));
    }
    Ok(format!(
        "mu={friction} dx={distance:.5} reference={expected:.5} final_vx={:.5}",
        last.v.x
    ))
}

pub(super) fn tumble(r: &Record) -> Result<String, String> {
    let step = first_support(r)?;
    let before = &r.frames[step - 1].states[0];
    let after = &r.frames[step].states[0];
    let last = &r.last().states[0];
    let up = last.pose.rotation * Vector::Y;
    if before.w.length() > 1e-4 || after.w.z <= 0.0 || up.x > -0.99 {
        return Err(format!(
            "step={step} 未由接触向左翻倒: w_before={} w_after={} final_up={up}",
            before.w, after.w
        ));
    }
    at_rest(r, 0.45)?;
    Ok(format!(
        "impulse_step={step} wz_after={:.5} final_y={:.5} final_up={up:.5}",
        after.w.z, last.com.y
    ))
}
