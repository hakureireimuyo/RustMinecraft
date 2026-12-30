use super::{ABS_TOLERANCE, HZ, Record, Rotation, Vector};

pub(super) const WALL_BUDGET: f32 = 0.005;

pub(super) fn arch(r: &Record, offset: bool) -> Result<String, String> {
    let initial = &r.frames[0].states[0];
    // Two 0.30 kg legs at y=.75 and one 0.48 kg beam at y=1.7.
    let com_y = (0.6 * 0.75 + 0.48 * 1.7) / 1.08;
    if (initial.mass - 1.08).abs() > ABS_TOLERANCE || (initial.com.y - com_y).abs() > ABS_TOLERANCE
    {
        return Err(format!(
            "复合体质量或质心偏差: m={} com={}",
            initial.mass, initial.com
        ));
    }
    if !offset {
        for (step, f) in r.frames.iter().enumerate() {
            let s = &f.states[0];
            let expected = Vector::new(-2.0 + 5.0 * step as f32 / HZ as f32, 0.0, 0.5);
            if !f.contacts.is_empty()
                || s.pose.translation.distance(expected) > ABS_TOLERANCE
                || s.v.distance(5.0 * Vector::X) > ABS_TOLERANCE
                || super::rotation_error(s.pose.rotation, Rotation::IDENTITY) > ABS_TOLERANCE
            {
                return Err(format!("step={step} 拱架应无碰撞穿过: {f:?}"));
            }
        }
        return Ok(format!(
            "clear origin_x={:.5} com_y={com_y:.5}",
            r.last().states[0].pose.translation.x
        ));
    }
    // The front of the leg reaches x=0 after (2 - .25) / 5 seconds.
    let step = r.first_impulse().ok_or("支腿没有撞到石块")?;
    let f = &r.frames[step];
    let s = &f.states[0];
    if !(21..=22).contains(&step)
        || f.contacts.iter().any(|c| {
            r.parts[c.from].name != "stone[0,0,0]"
                || r.parts[c.to].name != "leg-z"
                || c.normal.distance(-Vector::X) > ABS_TOLERANCE
        })
        || s.v.x >= 5.0
        || s.w.length() <= ABS_TOLERANCE
    {
        return Err(format!(
            "step={step} 预期石块撞击负 Z 支腿并使拱架偏转: {f:?}"
        ));
    }
    Ok(format!(
        "impulse_step={step} stone[0,0,0] -> leg-z vx={:.5} w={:.5}",
        s.v.x, s.w
    ))
}

pub(super) fn wall(r: &Record, ccd: bool) -> Result<String, String> {
    let first_x = r.frames[1].states[0].com.x;
    let last = &r.last().states[0];
    if !ccd {
        // Negative control: one step spans x=-2..+2 and both endpoints miss the stone.
        if r.max_ccd_substeps != 0
            || r.first_impulse().is_some()
            || r.first_limited_step().is_some()
            || (first_x - 2.0).abs() > ABS_TOLERANCE
        {
            return Err(format!(
                "离散负对照未复现穿墙，请重新核对基准: step=1 x={first_x}"
            ));
        }
        return Ok(format!("ccd=off tunneled=true step1_x={first_x:.5}"));
    }
    // Test non-tunneling and eventual recovery separately from the transient penetration budget.
    for (i, f) in r.frames.iter().enumerate().skip(1) {
        if f.states[0].com.x >= 0.0 {
            return Err(format!(
                "step={i} CCD 球心已越过墙面 x=0: {:?}",
                f.states[0]
            ));
        }
    }
    let step = r.first_impulse().ok_or("只有位移限制，没有墙面冲量")?;
    let hit = &r.frames[step];
    if r.max_ccd_substeps != 1
        || (first_x - (r.linear_slop - 0.125)).abs() > ABS_TOLERANCE
        || r.first_limited_step() != Some(1)
        || step != 2
        || (last.com.x + 0.125).abs() > WALL_BUDGET
        || last.v.length() > 0.01
        || (hit.impulse() - 240.0).abs() > 0.01
        || hit.contacts.iter().any(|c| {
            r.parts[c.from].name != "stone[0,1,0]"
                || r.parts[c.to].name != "ball"
                || c.normal.distance(-Vector::X) > ABS_TOLERANCE
        })
    {
        return Err(format!(
            "step={step} CCD 撞墙的格、冲量或速度有误: {hit:?} end={last:?}"
        ));
    }
    let (peak_step, depth) = r.wall_peak();
    let transient = if depth > WALL_BUDGET { "MISS" } else { "OK" };
    Ok(format!(
        "ccd=on tunneled=false limited_step=1 impulse_step={step} step1_x={first_x:.5} J={:.5} final_x={:.6} peak_penetration={depth:.8} peak_step={peak_step} budget={WALL_BUDGET} transient={transient}",
        hit.impulse(),
        last.com.x
    ))
}
