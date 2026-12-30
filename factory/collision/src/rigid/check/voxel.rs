use super::{ABS_TOLERANCE, HZ, Record, Vector};
use crate::rigid::{
    VOXEL_DEPTH_BUDGET,
    voxel::{Gate, VoxelPart},
};
use mc_content::block::{STONE, StateId};

pub(super) fn shot(r: &Record, gate: Gate) -> Result<String, String> {
    let trace = r.voxel.as_ref().ok_or("没有体素记录")?;
    let target = match gate {
        Gate::Stone => StateId::default_for(STONE),
        Gate::Open => Some(StateId::AIR),
        Gate::Slab { upper } => Some(StateId::stone_slab(upper)),
        Gate::Missing => None,
    };
    // The forward surface travels 3.75 cells to x=0 in exactly one second.
    let missing = matches!(gate, Gate::Missing);
    let end = if missing { HZ - 1 } else { 2 * HZ };
    if trace.target != target
        || trace.missing != missing.then_some([0, 16, 0])
        || r.frames.len() != end + 1
    {
        return Err(format!(
            "目标格、缺格或记录长度不符: target={:?} missing={:?} last_step={}",
            trace.target,
            trace.missing,
            r.frames.len() - 1
        ));
    }
    let hit = r.first_impulse();
    let blocked = matches!(gate, Gate::Stone | Gate::Slab { upper: true });
    if blocked != hit.is_some() || hit.is_some_and(|s| !(HZ..=HZ + 1).contains(&s)) {
        return Err(format!("预期阻挡={blocked}，实际首次冲量步={hit:?}"));
    }
    for (step, f) in r.frames.iter().enumerate() {
        let s = &f.states[0];
        let bounced = hit.is_some_and(|i| step >= i);
        let velocity = if bounced { -3.0 } else { 3.75 };
        let free = Vector::new(-3.9375 + 3.75 * step as f32 / HZ as f32, 16.75, 0.5);
        if (s.mass - 1.0).abs() > ABS_TOLERANCE
            || s.v.distance(velocity * Vector::X) > ABS_TOLERANCE
            || (!bounced && s.com.distance(free) > ABS_TOLERANCE)
            || (blocked && s.com.x >= 0.0)
            || (hit.is_some_and(|i| step > i) && s.com.x + 0.1875 >= 0.0)
            || (hit != Some(step) && !f.contacts.is_empty())
        {
            return Err(format!("step={step} 球的运动或接触不符: {f:?}"));
        }
    }
    if let Some(step) = hit {
        let f = &r.frames[step];
        let expected = VoxelPart {
            cell: [0, 16, 0],
            state: target.unwrap(),
            index: 0,
        };
        // m (1 + e) v = 1 * 1.8 * 3.75.
        if (f.impulse() - 6.75).abs() > ABS_TOLERANCE
            || f.contacts.iter().any(|c| {
                r.parts[c.from].voxel != Some(expected)
                    || r.parts[c.to].name != "ball"
                    || c.normal.distance(-Vector::X) > ABS_TOLERANCE
            })
        {
            return Err(format!("step={step} 命中格、部件、法线或冲量不符: {f:?}"));
        }
        let (peak_step, depth) = r.voxel_peak().unwrap();
        let transient = if depth > VOXEL_DEPTH_BUDGET {
            "MISS"
        } else {
            "OK"
        };
        Ok(format!(
            "hit {}[0,16,0] part=0 impulse_step={step} J={:.6} vx={:.6} peak_penetration={depth:.8} peak_step={peak_step} budget={VOXEL_DEPTH_BUDGET} transient={transient}",
            expected.state.key(),
            f.impulse(),
            r.last().states[0].v.x
        ))
    } else if missing {
        Ok(format!(
            "not_ready cell=[0,16,0] pending_step={} last_step={end}",
            end + 1
        ))
    } else {
        Ok(format!(
            "clear state={} final_x={:.6}",
            target.unwrap().key(),
            r.last().states[0].com.x
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rigid::Experiment;

    #[test]
    fn same_shot_distinguishes_air_missing_stone_and_both_slab_states() {
        for gate in [
            Gate::Stone,
            Gate::Open,
            Gate::Missing,
            Gate::Slab { upper: false },
            Gate::Slab { upper: true },
        ] {
            let mut record = Record::run(Experiment::Voxel(gate)).unwrap();
            let report = shot(&record, gate).unwrap();
            if let Some(step) = record.first_impulse() {
                assert_eq!(
                    report.contains("transient=MISS"),
                    record.voxel_peak().unwrap().1 > VOXEL_DEPTH_BUDGET
                );
                let from = record.frames[step].contacts[0].from;
                record.parts[from].voxel.as_mut().unwrap().index += 1;
            } else if matches!(gate, Gate::Missing) {
                record.voxel.as_mut().unwrap().missing = None;
            } else {
                record.frames[HZ].states[0].com.x += 1.0;
            }
            assert!(shot(&record, gate).is_err());
        }
    }
}
