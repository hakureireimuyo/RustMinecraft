use super::{CASES, Experiment, HZ, Record, Vector, view};
use mc_view::{FrameOpts, Input, KeyCode, Panel};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub span: f32,
    pub target: Vector,
}

impl Camera {
    fn preset(experiment: Experiment) -> Self {
        let (span, target) = match experiment {
            Experiment::Impact(_) => (4.2, Vector::new(-0.25, 0.0, 0.0)),
            Experiment::Spin => (5.5, Vector::ZERO),
            Experiment::Drop { .. } => (4.0, 1.2 * Vector::Y),
            Experiment::Slide { .. } => (6.8, Vector::new(1.5, 0.5, 0.0)),
            Experiment::Tumble => (5.5, Vector::new(-0.5, 1.5, 0.0)),
            Experiment::Arch { .. } => (6.5, Vector::new(0.5, 1.0, 0.8)),
            Experiment::Wall { .. } => (8.5, Vector::new(2.0, 1.5, 0.5)),
            Experiment::Voxel(_) => (8.5, Vector::new(0.0, 16.5, 0.5)),
        };
        Self {
            yaw: if matches!(experiment, Experiment::Arch { .. }) {
                -58.0
            } else {
                -28.0
            },
            pitch: if matches!(experiment, Experiment::Voxel(_)) {
                26.0
            } else {
                20.0
            },
            span,
            target,
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        let err =
            "--camera 需要 yaw,pitch,span,x,y,z：角度 ±180,±85，跨度 0.5..64，目标各分量 ±128";
        let values = value
            .split(',')
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| err)?;
        let &[yaw, pitch, span, x, y, z] = values.as_slice() else {
            return Err(err.into());
        };
        let target = Vector::new(x, y, z);
        if !(yaw.abs() <= 180.0
            && pitch.abs() <= 85.0
            && (0.5..=64.0).contains(&span)
            && target.is_finite()
            && target.abs().max_element() <= 128.0)
        {
            return Err(err.into());
        }
        Ok(Self {
            yaw,
            pitch,
            span,
            target,
        })
    }

    pub fn basis(self) -> (Vector, Vector, Vector) {
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let eye = Vector::new(sy * cp, sp, cy * cp);
        let right = Vector::new(cy, 0.0, -sy);
        (right, eye.cross(right), eye)
    }

    fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw - dx + 180.0).rem_euclid(360.0) - 180.0;
        self.pitch = (self.pitch + dy).clamp(-85.0, 85.0);
    }
}

pub(crate) struct Session {
    case: usize,
    pub(super) record: Record,
    pub(super) camera: Camera,
    pub(crate) step: usize,
    pub(super) direction: i8,
    pub(super) speed: f32,
    fraction: f64,
}

pub(crate) fn parse(args: &[String]) -> Result<(Session, FrameOpts), String> {
    let mut frame = FrameOpts::default();
    let (mut case, mut step, mut camera) = (None, 0, None);
    for pair in args.chunks(2) {
        let flag = pair[0].as_str();
        let value = pair
            .get(1)
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("选项 `{flag}` 缺少参数"))?;
        match flag {
            "--case" if case.is_some() => return Err("只指定一个 --case".into()),
            "--case" => {
                case = Some(CASES.iter().position(|c| c.0 == value).ok_or_else(|| {
                    format!("未知刚体场景 `{value}`；可选：{}", super::case_names())
                })?)
            }
            "--step" => step = value.parse().map_err(|_| "--step 需要非负整数")?,
            "--camera" => camera = Some(Camera::parse(value)?),
            _ => frame.set(flag, value)?,
        }
    }
    let case = case.ok_or("刚体回放需要 --case")?;
    let mut session = Session::new(case)?;
    let end = session.record.frames.len() - 1;
    if step > end {
        return Err(format!("{} 的 --step 范围为 0..{end}", session.name()));
    }
    session.step = step;
    if let Some(camera) = camera {
        session.camera = camera;
    }
    Ok((session, frame))
}

impl Session {
    fn new(case: usize) -> Result<Self, String> {
        let experiment = CASES[case].1;
        Ok(Self {
            case,
            record: Record::run(experiment)?,
            camera: Camera::preset(experiment),
            step: 0,
            direction: 0,
            speed: 1.0,
            fraction: 0.0,
        })
    }

    pub(crate) fn name(&self) -> &'static str {
        CASES[self.case].0
    }

    fn seek(&mut self, step: usize) {
        self.step = step.min(self.record.frames.len() - 1);
        self.direction = 0;
        self.fraction = 0.0;
    }

    fn replay(&self) -> String {
        let Camera {
            yaw,
            pitch,
            span,
            target: t,
        } = self.camera;
        format!(
            "collision inspect --case {} --step {} --camera {yaw},{pitch},{span},{},{},{}",
            self.name(),
            self.step,
            t.x,
            t.y,
            t.z
        )
    }

    pub(crate) fn report(&self) -> String {
        let r = &self.record;
        let frame = &r.frames[self.step];
        let mut out = format!(
            "=== FACTORY INSPECT [rigid / {}] ===\nreplay: {}\nstep={}/{} t={:.6}s hz={HZ} gravity={} first_impulse={}\n",
            self.name(),
            self.replay(),
            self.step,
            r.frames.len() - 1,
            self.step as f32 / HZ as f32,
            r.gravity,
            r.first_impulse()
                .map_or_else(|| "none".into(), |s| s.to_string())
        );
        if let Experiment::Wall { ccd } = CASES[self.case].1 {
            writeln!(
                out,
                "max_ccd_substeps={} linear_slop={} first_limited_step={}",
                r.max_ccd_substeps,
                r.linear_slop,
                r.first_limited_step()
                    .map_or_else(|| "none".into(), |i| i.to_string())
            )
            .unwrap();
            if ccd {
                let (step, depth) = r.wall_peak();
                writeln!(out, "peak_penetration={depth:.8} peak_step={step}").unwrap();
            }
        }
        if let Some(trace) = &r.voxel {
            let count = r.parts.iter().filter(|p| p.voxel.is_some()).count();
            writeln!(
                out,
                "voxel_boxes={count} target={:?} state={}",
                super::voxel::TARGET,
                trace.target.map_or("unknown", |s| s.key())
            )
            .unwrap();
            if let Some(cell) = trace.missing {
                let section = super::voxel::section(cell).map_or_else(
                    || "outside".into(),
                    |s| format!("[{},{},{}]", s.x, s.y, s.z),
                );
                writeln!(
                    out,
                    "not_ready pending_step={} cell={cell:?} section={section}",
                    r.frames.len()
                )
                .unwrap();
            }
            if let Some((step, depth)) = r.voxel_peak() {
                writeln!(
                    out,
                    "peak_penetration={depth:.8} peak_step={step} budget={}",
                    super::VOXEL_DEPTH_BUDGET
                )
                .unwrap();
            }
        }
        for part in r
            .parts
            .iter()
            .filter(|p| r.voxel.is_none() || p.voxel.is_none())
        {
            let owner = part.body.map_or("fixed", |i| frame.states[i].name);
            writeln!(
                out,
                "part={} owner={owner} local={} mu={} e={}",
                part.name, part.local.translation, part.friction, part.restitution
            )
            .unwrap();
        }
        for s in &frame.states {
            writeln!(out, "{} mass={:.4} origin={:.6} com={:.6} q_xyzw={:.6?} v={:.6} w={:.6} L_spin={:.6} sleeping={} ccd_active={}",
                s.name, s.mass, s.pose.translation, s.com, s.pose.rotation, s.v, s.w, s.spin, s.sleeping, s.ccd_active).unwrap();
        }
        writeln!(
            out,
            "contacts={} sum_Jn={:.6}",
            frame.contacts.len(),
            frame.impulse()
        )
        .unwrap();
        for c in &frame.contacts {
            if r.voxel.is_some()
                && let Some(v) = r.parts[c.from].voxel
            {
                writeln!(
                    out,
                    "hit cell={:?} state={} part={}",
                    v.cell,
                    v.state.key(),
                    v.index
                )
                .unwrap();
            }
            writeln!(
                out,
                "{} -> {} point={:.6} normal={:.6} Jn={:.6}",
                r.parts[c.from].name, r.parts[c.to].name, c.point, c.normal, c.impulse
            )
            .unwrap();
        }
        out
    }
}

impl Panel for Session {
    const TITLE: &'static str =
        "collision | Rigid / Space Play / H Impulse / Drag Orbit / P Replay";

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        view::draw(self, width.max(640) as usize, height.max(420) as usize)
    }

    fn input(&mut self, event: Input) -> Result<bool, String> {
        use KeyCode::*;
        let (key, shift) = match event {
            Input::Key(k, shift) => (k, shift),
            Input::Scroll(n) => {
                self.camera.span = (self.camera.span * 0.88_f32.powf(n)).clamp(0.5, 64.0);
                return Ok(true);
            }
            Input::Cursor {
                drag: Some((x, y)), ..
            } => {
                self.camera.orbit(x * 0.3, y * 0.3);
                return Ok(true);
            }
            _ => return Ok(false),
        };
        let end = self.record.frames.len() - 1;
        match key {
            Tab => {
                *self =
                    Self::new((self.case + if shift { CASES.len() - 1 } else { 1 }) % CASES.len())?
            }
            KeyR => {
                self.seek(0);
                self.camera = Camera::preset(CASES[self.case].1);
                self.speed = 1.0;
            }
            KeyP => {
                println!("{}", self.replay());
                return Ok(false);
            }
            Space => {
                let direction = if shift { -1 } else { 1 };
                if self.direction == direction || (!shift && self.direction != 0) {
                    self.seek(self.step);
                } else {
                    if direction > 0 && self.step == end {
                        self.seek(0);
                    }
                    if direction < 0 && self.step == 0 {
                        self.seek(end);
                    }
                    self.direction = direction;
                    self.fraction = 0.0;
                }
            }
            ArrowLeft => self.seek(self.step.saturating_sub(1)),
            ArrowRight => self.seek(self.step + 1),
            ArrowDown => self.speed = (self.speed * 0.5).max(0.125),
            ArrowUp => self.speed = (self.speed * 2.0).min(1.0),
            KeyH => {
                if let Some(step) = self.record.first_impulse() {
                    self.seek(step);
                }
            }
            KeyF => {
                let f = &self.record.frames[self.step];
                self.camera.target = f
                    .contacts
                    .first()
                    .map_or_else(|| f.states.last().unwrap().com, |c| c.point);
            }
            KeyJ => self.camera.orbit(5.0, 0.0),
            KeyL => self.camera.orbit(-5.0, 0.0),
            KeyI => self.camera.orbit(0.0, 5.0),
            KeyK => self.camera.orbit(0.0, -5.0),
            KeyW | KeyS | KeyA | KeyD | KeyQ | KeyE => {
                let (right, _, _) = self.camera.basis();
                let delta = match key {
                    KeyW => Vector::Y.cross(right),
                    KeyS => right.cross(Vector::Y),
                    KeyA => -right,
                    KeyD => right,
                    KeyQ => -Vector::Y,
                    _ => Vector::Y,
                };
                self.camera.target = (self.camera.target + delta * self.camera.span * 0.05)
                    .clamp(Vector::splat(-128.0), Vector::splat(128.0));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn tick(&mut self, dt: f32) -> bool {
        if self.direction == 0 {
            return false;
        }
        self.fraction += f64::from(dt) * HZ as f64 * f64::from(self.speed);
        let count = self.fraction.floor() as usize;
        self.fraction -= count as f64;
        let end = self.record.frames.len() - 1;
        self.step = if self.direction > 0 {
            self.step.saturating_add(count).min(end)
        } else {
            self.step.saturating_sub(count)
        };
        if (self.direction > 0 && self.step == end) || (self.direction < 0 && self.step == 0) {
            self.seek(self.step);
        }
        true
    }
}
