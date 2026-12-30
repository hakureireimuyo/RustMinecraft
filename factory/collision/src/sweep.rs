//! A single translation, not a physics step. The probe never changes the cast.

use mc_content::block::{AIR, BlockId, STONE, STONE_SLAB, StateId};
use parry3d::math::{Pose, Vector};
use parry3d::query::{ShapeCastHit, ShapeCastOptions, ShapeCastStatus, cast_shapes};
use parry3d::shape::Cuboid;

mod panel;
mod session;
pub(crate) use session::{case_names, check, parse};

const CELL: Vector = Vector::new(0.0, 8.0, 0.0);
const TIME_TOLERANCE: f64 = 1e-5;
const POSITION_TOLERANCE: f64 = 1e-4;

#[derive(Clone, Copy, Debug)]
struct Sweep {
    start: Vector,
    delta: Vector,
    side: f32,
    block: BlockId,
}

const WALL: Sweep = Sweep {
    start: Vector::new(-1.0, 8.5, 0.5),
    delta: Vector::new(3.0, 0.0, 0.0),
    side: 0.5,
    block: STONE,
};

// Hand-computed expectations, independent of both implementations.
const CASES: &[(&str, Sweep, Option<f64>)] = &[
    ("wall", WALL, Some(0.25)),
    ("empty", Sweep { block: AIR, ..WALL }, None),
    (
        "overlap",
        Sweep {
            start: Vector::new(0.0, 8.5, 0.5),
            ..WALL
        },
        Some(0.0),
    ),
    (
        "graze",
        Sweep {
            start: Vector::new(-1.0, 9.25, 0.5),
            ..WALL
        },
        Some(0.25),
    ),
    (
        "gap",
        Sweep {
            start: Vector::new(-1.0, 9.3125, 0.5),
            ..WALL
        },
        None,
    ),
    (
        "slab",
        Sweep {
            block: STONE_SLAB,
            start: Vector::new(-1.0, 8.8125, 0.5),
            ..WALL
        },
        None,
    ),
];

#[derive(Clone, Copy, Debug)]
struct Obstacle {
    min: Vector,
    max: Vector,
}

impl Sweep {
    fn center(self, t: f32) -> Vector {
        self.start + self.delta * t
    }

    fn obstacle(self) -> Result<Option<Obstacle>, String> {
        let state = StateId::default_for(self.block).ok_or("未知的实验方块")?;
        match state.collision().boxes() {
            [] => Ok(None),
            [bounds] => Ok(Some(Obstacle {
                min: CELL + Vector::from_array(bounds.min_vec3().to_array()),
                max: CELL + Vector::from_array(bounds.max_vec3().to_array()),
            })),
            _ => Err(format!(
                "{} 有多个碰撞框，本工位只接受单箱或空形状",
                state.key()
            )),
        }
    }

    fn cast(self, target: Obstacle) -> Result<Option<ShapeCastHit>, String> {
        cast_shapes(
            &Pose::from_translation(self.start),
            self.delta,
            &Cuboid::new(Vector::splat(self.side * 0.5)),
            &Pose::from_translation((target.min + target.max) * 0.5),
            Vector::ZERO,
            &Cuboid::new((target.max - target.min) * 0.5),
            ShapeCastOptions::with_max_time_of_impact(1.0),
        )
        .map_err(|_| "Parry 不支持这对形状，不能将查询失败当作无碰撞".into())
    }

    // Intersect the center segment with the box expanded by the moving half-size.
    // Use closed intervals: a tangent is contact, not necessarily a blocking event.
    fn reference(self, target: Obstacle) -> Option<(f64, f64)> {
        let half = f64::from(self.side) * 0.5;
        let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
        for axis in 0..3 {
            let p = f64::from(self.start[axis]);
            let v = f64::from(self.delta[axis]);
            let lo = f64::from(target.min[axis]) - half;
            let hi = f64::from(target.max[axis]) + half;
            if v == 0.0 {
                if !(lo..=hi).contains(&p) {
                    return None;
                }
                continue;
            }
            let a = (lo - p) / v;
            let b = (hi - p) / v;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return None;
            }
        }
        Some((enter, exit))
    }
}

struct Record {
    sweep: Sweep,
    target: Option<Obstacle>,
    hit: Option<ShapeCastHit>,
    interval: Option<(f64, f64)>,
}

impl Record {
    fn run(sweep: Sweep) -> Result<Self, String> {
        let target = sweep.obstacle()?;
        let hit = match target {
            Some(target) => sweep.cast(target)?,
            None => None,
        };
        if let Some(hit) = hit
            && !(0.0..=1.0).contains(&hit.time_of_impact)
        {
            return Err(format!(
                "Parry 接触时刻超出本次扫掠：{hit:?}，输入 {sweep:?}"
            ));
        }
        let interval = target.and_then(|target| sweep.reference(target));
        Ok(Self {
            sweep,
            target,
            hit,
            interval,
        })
    }

    fn at(&self, t: f32) -> &'static str {
        let Some(target) = self.target else {
            return "clear";
        };
        let center = self.sweep.center(t);
        let half = self.sweep.side * 0.5;
        let gap = (target.min - center).max(center - target.max).max_element() - half;
        if gap > 0.0 {
            "clear"
        } else if gap == 0.0 {
            "touch"
        } else {
            "overlap"
        }
    }

    fn agrees(&self) -> bool {
        match (self.hit, self.interval) {
            (None, None) => true,
            (Some(hit), Some((enter, _))) => {
                let center = self.sweep.center(hit.time_of_impact);
                matches!(
                    hit.status,
                    ShapeCastStatus::Converged | ShapeCastStatus::PenetratingOrWithinTargetDist
                ) && (f64::from(hit.time_of_impact) - enter).abs() <= TIME_TOLERANCE
                    && (0..3).all(|i| {
                        let expected =
                            f64::from(self.sweep.start[i]) + f64::from(self.sweep.delta[i]) * enter;
                        (f64::from(center[i]) - expected).abs() <= POSITION_TOLERANCE
                    })
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
