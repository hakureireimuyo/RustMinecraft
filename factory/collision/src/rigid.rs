//! Only initial conditions go into Rapier. Checks and observers consume the same short recording.

mod check;
mod course;
mod scene;
mod session;
#[cfg(test)]
mod tests;
mod view;
mod voxel;

pub(crate) use check::check;
use rapier3d::prelude::{Pose, RigidBody, Rotation, SharedShape, Vector};
use scene::{CASES, Experiment, Scene};
pub(crate) use session::parse;
use voxel::{Fixture, Trace};

const HZ: usize = 60;
const UNIT_TOLERANCE: f32 = 1e-5;
const VOXEL_DEPTH_BUDGET: f32 = 1e-4;

pub(crate) fn case_names() -> String {
    CASES.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")
}

pub(crate) fn is_case(name: &str) -> bool {
    CASES.iter().any(|c| c.0 == name)
}

struct Part {
    name: String,
    body: Option<usize>,
    local: Pose,
    shape: SharedShape,
    friction: f32,
    restitution: f32,
    voxel: Option<voxel::VoxelPart>,
}

#[derive(Debug, PartialEq)]
struct State {
    name: &'static str,
    pose: Pose,
    com: Vector,
    mass: f32,
    v: Vector,
    w: Vector,
    spin: Vector,
    sleeping: bool,
    ccd_active: bool,
}

impl State {
    fn read(name: &'static str, body: &RigidBody) -> Self {
        let q = *body.rotation();
        let inertia = body
            .mass_properties()
            .local_mprops
            .reconstruct_inertia_matrix();
        Self {
            name,
            pose: *body.position(),
            com: body.center_of_mass(),
            mass: body.mass(),
            v: body.linvel(),
            w: body.angvel(),
            spin: q * (inertia * (q.conjugate() * body.angvel())),
            sleeping: body.is_sleeping(),
            ccd_active: body.is_ccd_active(),
        }
    }

    fn momentum_and_energy(&self) -> (Vector, Vector, f32) {
        let p = self.mass * self.v;
        // Both bodies' angular momenta must refer to the same fixed origin.
        let angular = self.com.cross(p) + self.spin;
        let energy = 0.5 * (p.dot(self.v) + self.spin.dot(self.w));
        (p, angular, energy)
    }
}

#[derive(Debug, PartialEq)]
struct Contact {
    from: usize,
    to: usize,
    point: Vector,
    normal: Vector,
    impulse: f32,
}

#[derive(Debug, PartialEq)]
struct Frame {
    states: Vec<State>,
    contacts: Vec<Contact>,
}

impl Frame {
    fn impulse(&self) -> f32 {
        self.contacts.iter().fold(0.0, |sum, c| sum + c.impulse)
    }

    fn read(scene: &Scene) -> Result<Self, String> {
        let world = &scene.world;
        if !world.quarantine().is_empty() {
            return Err("Rapier 隔离了数值异常的物体，不能继续回放".into());
        }
        let mut states = Vec::new();
        for &(name, handle) in &scene.bodies {
            let s = State::read(name, &world.bodies[handle]);
            if !(s.pose.translation.is_finite()
                && s.com.is_finite()
                && s.v.is_finite()
                && s.w.is_finite()
                && s.spin.is_finite()
                && s.mass > 0.0
                && s.mass.is_finite()
                && (s.pose.rotation.length() - 1.0).abs() <= UNIT_TOLERANCE)
            {
                return Err(format!("无效刚体状态 {s:?}"));
            }
            states.push(s);
        }
        let mut contacts = Vec::new();
        for pair in world.contact_pairs() {
            let a = world.colliders[pair.collider1].user_data as usize;
            let b = world.colliders[pair.collider2].user_data as usize;
            let body = |i: usize| scene.parts[i].body;
            // Sleeping islands retain old solver impulses; these are not fresh contacts.
            if ![a, b]
                .into_iter()
                .filter_map(body)
                .any(|i| !states[i].sleeping)
            {
                continue;
            }
            // Report the normal impulse ON the dynamic body (on the box for ball vs box).
            let (from, to, sign) = if body(a) > body(b) {
                (b, a, -1.0)
            } else {
                (a, b, 1.0)
            };
            for manifold in pair.solver_manifolds() {
                for sc in &manifold.data.solver_contacts {
                    let [id] = sc.contact_indices();
                    let impulse = manifold.points[id as usize].data.impulse;
                    if impulse == 0.0 {
                        continue;
                    }
                    let (p, q) = manifold.data.solver_contact_world_points(sc, &world.bodies);
                    let point = (p + q) * 0.5;
                    let normal = manifold.data.normal * sign;
                    if !(point.is_finite()
                        && normal.is_normalized()
                        && impulse.is_finite()
                        && impulse > 0.0)
                    {
                        return Err(format!(
                            "无效接触 point={point} normal={normal} J={impulse}"
                        ));
                    }
                    contacts.push(Contact {
                        from,
                        to,
                        point,
                        normal,
                        impulse,
                    });
                }
            }
        }
        Ok(Self { states, contacts })
    }
}

struct Record {
    gravity: Vector,
    max_ccd_substeps: usize,
    linear_slop: f32,
    parts: Vec<Part>,
    frames: Vec<Frame>,
    voxel: Option<Trace>,
}

impl Record {
    fn run(experiment: Experiment) -> Result<Self, String> {
        Self::simulate(experiment.build()?, experiment.steps())
    }

    fn simulate(mut scene: Scene, steps: usize) -> Result<Self, String> {
        let mut frames = Vec::with_capacity(steps + 1);
        let mut missing = None;
        for step in 0..=steps {
            let frame = Frame::read(&scene).map_err(|e| format!("step={step} {e}"))?;
            if let Some(fixture) = &scene.voxel {
                let [body] = frame.states.as_slice() else {
                    return Err("局部体素实验需要一个动态刚体".into());
                };
                let dt = scene.world.integration_parameters.dt;
                match fixture {
                    Fixture::Gate(grid) if step < steps => {
                        let end = body.com + body.v * dt;
                        missing = grid.missing_on_path(body.com.to_array(), end.to_array());
                    }
                    Fixture::Gate(_) => {}
                    Fixture::Course(course) => course
                        .check_bounds(body, scene.world.gravity, if step < steps { dt } else { 0.0 })
                        .map_err(|e| format!("step={step} {e}"))?,
                }
            }
            frames.push(frame);
            if missing.is_some() || step == steps {
                break;
            }
            scene.world.step();
        }
        Ok(Self {
            gravity: scene.world.gravity,
            max_ccd_substeps: scene.world.integration_parameters.max_ccd_substeps,
            linear_slop: scene.world.integration_parameters.allowed_linear_error(),
            parts: scene.parts,
            frames,
            voxel: scene.voxel.map(|fixture| match fixture {
                Fixture::Gate(grid) => Trace::Gate {
                    target: grid.state(voxel::TARGET),
                    missing,
                },
                Fixture::Course(course) => Trace::Course(course),
            }),
        })
    }

    fn last(&self) -> &Frame {
        self.frames.last().unwrap()
    }

    fn first_impulse(&self) -> Option<usize> {
        self.frames.iter().position(|f| !f.contacts.is_empty())
    }

    // Only used for the wall's force-free shot. This is not a substep TOI.
    fn first_limited_step(&self) -> Option<usize> {
        let initial = &self.frames[0].states[0];
        self.frames.iter().enumerate().skip(1).find_map(|(i, f)| {
            let free_x = initial.com.x + initial.v.x * i as f32 / HZ as f32;
            (f.states[0].com.x < free_x - 1e-4).then_some(i)
        })
    }

    fn wall_peak(&self) -> (usize, f32) {
        self.x_plane_peak(0.125)
    }

    fn voxel_peak(&self) -> Option<(usize, f32)> {
        if !matches!(self.voxel, Some(Trace::Gate { .. })) {
            return None;
        }
        self.first_impulse()?;
        Some(self.x_plane_peak(voxel::RADIUS))
    }

    // Both shot fixtures hit the near face at x=0; a clear passage has no wall to measure.
    fn x_plane_peak(&self, radius: f32) -> (usize, f32) {
        self.frames
            .iter()
            .enumerate()
            .map(|(i, f)| (i, (f.states[0].com.x + radius).max(0.0)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
    }
}
