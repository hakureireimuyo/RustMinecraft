mod ground;
mod obstacles;
mod voxel;

use super::{CASES, Experiment, HZ, Record, Rotation, UNIT_TOLERANCE, Vector};

const ABS_TOLERANCE: f32 = 1e-4;
const FREE_DRIFT_LIMIT: f32 = 0.01;

fn rotation_error(a: Rotation, b: Rotation) -> f32 {
    // Opposite unit quaternions represent the same orientation.
    (a - b).length().min((a + b).length())
}

fn check_impact(record: &Record, height: f32) -> Result<String, String> {
    // Frictionless impact, restitution 1. The sphere's normal goes through its center.
    let izz = 5.0 / 6.0;
    let j = 4.0 / (1.5 + height * height / izz);
    let omega = -height * j / izz;
    let mut impact = None;
    for (step, frame) in record.frames.iter().enumerate().skip(1) {
        let impulse = frame.impulse();
        let a = &frame.states[0];
        let b = &frame.states[1];
        let (pa, la, ea) = a.momentum_and_energy();
        let (pb, lb, eb) = b.momentum_and_energy();
        let dp = (pa + pb - 2.0 * Vector::X).length();
        let dl = (la + lb + 2.0 * height * Vector::Z).length();
        let de = (ea + eb - 2.0).abs();
        if !(impulse.is_finite()
            && dp <= ABS_TOLERANCE
            && dl <= ABS_TOLERANCE
            && de <= ABS_TOLERANCE
            && (a.pose.rotation.length() - 1.0).abs() <= UNIT_TOLERANCE
            && (b.pose.rotation.length() - 1.0).abs() <= UNIT_TOLERANCE)
        {
            return Err(format!(
                "step={step} J={impulse} dP={dp} dL={dl} dE={de} ball_q={:?} box_q={:?}",
                a.pose.rotation, b.pose.rotation
            ));
        }
        if impulse > 0.0 {
            // The analytic contact (0.5 s) is on the boundary between two steps.
            if impact.is_some() {
                return Err(format!("step={step} 重复接触冲量 J={impulse}"));
            }
            if !(HZ / 2..=HZ / 2 + 1).contains(&step) || (impulse - j).abs() > ABS_TOLERANCE {
                return Err(format!("step={step} J={impulse}, expected t=0.5 J={j}"));
            }
            impact = Some((step, impulse, b.pose.rotation));
        }
        let (transfer, wz) = if impact.is_some() {
            (j, omega)
        } else {
            (0.0, 0.0)
        };
        if !(a.v.distance((2.0 - transfer) * Vector::X) <= ABS_TOLERANCE
            && b.v.distance(0.5 * transfer * Vector::X) <= ABS_TOLERANCE
            && a.w.length() <= ABS_TOLERANCE
            && b.w.distance(wz * Vector::Z) <= ABS_TOLERANCE)
        {
            return Err(format!(
                "step={step} ball_v={} box_v={} ball_w={} box_w={}, expected vx=({}, {}) box_wz={wz}",
                a.v,
                b.v,
                a.w,
                b.w,
                2.0 - transfer,
                transfer / 2.0
            ));
        }
        if let Some((first, _, q)) = impact {
            let angle = omega * (step - first) as f32 / HZ as f32;
            let expected = Rotation::from_rotation_z(angle) * q;
            if rotation_error(b.pose.rotation, expected) > ABS_TOLERANCE {
                return Err(format!(
                    "step={step} 碰撞后姿态偏差 q={:?} expected={expected:?}",
                    b.pose.rotation
                ));
            }
        }
    }
    let (step, impulse, _) = impact.ok_or("未测到接触冲量")?;
    let a = &record.last().states[0];
    let b = &record.last().states[1];
    Ok(format!(
        "impulse_step={step} J={impulse:.6} ball_vx={:.6} box_vx={:.6} box_wz={:.6} box_Lz={:.6} q={:.6?}",
        a.v.x, b.v.x, b.w.z, b.spin.z, b.pose.rotation
    ))
}

fn check_spin(record: &Record) -> Result<String, String> {
    let initial = Vector::new(1.0, 2.0, 3.0);
    // The box starts aligned with the world. Use its analytic principal moments.
    let l0 = Vector::new(13.0, 10.0, 5.0) * initial / 12.0;
    let e0 = 0.5 * l0.dot(initial);
    let mut max_dl = 0.0_f32;
    let mut max_de = 0.0_f32;
    let mut max_dq = 0.0_f32;
    for (step, frame) in record.frames.iter().enumerate().skip(1) {
        let body = &frame.states[0];
        let (p, l, e) = body.momentum_and_energy();
        let dl = (l - l0).length() / l0.length();
        let de = (e - e0).abs() / e0;
        let dq = (body.pose.rotation.length() - 1.0).abs();
        if !(p.length() <= ABS_TOLERANCE
            && dl < FREE_DRIFT_LIMIT
            && de < FREE_DRIFT_LIMIT
            && dq <= UNIT_TOLERANCE)
        {
            return Err(format!("step={step} P={p} dL/L={dl} dE/E={de} |q|-1={dq}"));
        }
        max_dl = max_dl.max(dl);
        max_de = max_de.max(de);
        max_dq = max_dq.max(dq);
    }
    let body = &record.last().states[0];
    if body.w.distance(initial) <= ABS_TOLERANCE
        || rotation_error(body.pose.rotation, Rotation::IDENTITY) <= ABS_TOLERANCE
    {
        return Err(format!(
            "非主轴旋转未产生预期变化 w={} q={:?}",
            body.w, body.pose.rotation
        ));
    }
    Ok(format!(
        "steps={HZ} w={:.6} q={:.6?} max_dL/L={max_dl:.6e} max_dE/E={max_de:.6e} max_q_norm_error={max_dq:.6e}",
        body.w, body.pose.rotation
    ))
}

pub(crate) fn check() -> Result<(), String> {
    println!("=== RIGID [{HZ} Hz; ball impact reference: 0.5 s] ===");
    for &(name, experiment) in CASES {
        let record = Record::run(experiment).map_err(|e| format!("{name}: {e}"))?;
        let report = match experiment {
            Experiment::Impact(height) => check_impact(&record, height),
            Experiment::Spin => check_spin(&record),
            Experiment::Drop { restitution } => ground::drop_ball(&record, restitution),
            Experiment::Slide { friction } => ground::slide(&record, friction),
            Experiment::Tumble => ground::tumble(&record),
            Experiment::Arch { offset } => obstacles::arch(&record, offset),
            Experiment::Wall { ccd } => obstacles::wall(&record, ccd),
            Experiment::Voxel(gate) => voxel::shot(&record, gate),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        let label = match experiment {
            Experiment::Wall { ccd: false } => "CONTROL",
            Experiment::Wall { ccd: true } if record.wall_peak().1 > obstacles::WALL_BUDGET => {
                "LIMIT"
            }
            Experiment::Voxel(_)
                if record
                    .voxel_peak()
                    .is_some_and(|(_, depth)| depth > super::VOXEL_DEPTH_BUDGET) =>
            {
                "LIMIT"
            }
            _ => "PASS",
        };
        println!("{label} {name:8} {report}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rigid::State;
    use rapier3d::prelude::{ColliderBuilder, PhysicsWorld, RigidBodyBuilder};

    #[test]
    fn real_contacts_match_centered_and_mirrored_elastic_impacts() {
        for height in [0.0, 0.5, -0.5] {
            check_impact(&Record::run(Experiment::Impact(height)).unwrap(), height).unwrap();
        }
    }

    #[test]
    fn asymmetric_free_spin_preserves_world_momentum_and_energy_within_budget() {
        check_spin(&Record::run(Experiment::Spin).unwrap()).unwrap();
    }

    #[test]
    fn ground_reaction_restitution_friction_and_rest() {
        for restitution in [0.0, 0.8] {
            let r = Record::run(Experiment::Drop { restitution }).unwrap();
            ground::drop_ball(&r, restitution).unwrap();
            for f in &r.frames {
                assert!(!f.states[0].sleeping || f.contacts.is_empty());
            }
        }
        for friction in [0.0, 0.6] {
            let r = Record::run(Experiment::Slide { friction }).unwrap();
            ground::slide(&r, friction).unwrap();
        }
        let mut r = Record::run(Experiment::Tumble).unwrap();
        ground::tumble(&r).unwrap();
        let end = r.frames.len() - 1;
        r.frames[end - 1].states[0].w = Vector::X;
        assert!(ground::tumble(&r).is_err());
    }

    #[test]
    fn offset_arch_hits_a_specific_leg_not_the_overall_bounds() {
        for offset in [false, true] {
            let r = Record::run(Experiment::Arch { offset }).unwrap();
            obstacles::arch(&r, offset).unwrap();
            assert_eq!(r.frames[0].states.len(), 1);
            assert_eq!(r.parts.iter().filter(|p| p.body == Some(0)).count(), 3);
        }
    }

    #[test]
    fn wall_clamp_is_not_an_impulse_or_a_guarantee_of_zero_penetration() {
        let control = Record::run(Experiment::Wall { ccd: false }).unwrap();
        obstacles::wall(&control, false).unwrap();
        let mut r = Record::run(Experiment::Wall { ccd: true }).unwrap();
        assert_eq!(r.frames[0], control.frames[0]);
        assert_eq!(r.first_limited_step(), Some(1));
        assert_eq!(r.first_impulse(), Some(2));
        let report = obstacles::wall(&r, true).unwrap();
        assert_eq!(
            report.contains("transient=MISS"),
            r.wall_peak().1 > obstacles::WALL_BUDGET
        );
        r.frames[2].contacts.clear();
        assert!(obstacles::wall(&r, true).is_err());
    }

    #[test]
    fn rotated_inertia_and_orbital_momentum_use_world_axes() {
        let mut world = PhysicsWorld::new();
        let (handle, _) = world.insert(
            RigidBodyBuilder::dynamic()
                .translation(Vector::Y)
                .rotation(Vector::Z * std::f32::consts::FRAC_PI_2)
                .angvel(Vector::X)
                .linvel(2.0 * Vector::X),
            ColliderBuilder::cuboid(0.5, 1.0, 1.5).mass(1.0),
        );
        let body = &world.bodies[handle];
        let (p, l, e) = State::read("box", body).momentum_and_energy();
        // World X now coincides with local -Y, so Ixx = (1² + 3²) / 12.
        assert!(p.distance(2.0 * Vector::X) < ABS_TOLERANCE);
        assert!(l.distance(Vector::new(5.0 / 6.0, 0.0, -2.0)) < ABS_TOLERANCE);
        assert!((e - (2.0 + 5.0 / 12.0)).abs() < ABS_TOLERANCE);
        let q = *body.rotation();
        assert_eq!(rotation_error(q, -q), 0.0);
    }
}
