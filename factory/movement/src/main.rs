use content::block::{self, BlockId, StateId};
use glam::Vec3;
use movement_core::{CollisionWorld, Elytra, Movement, occupied};
use simulation::{Cell, Object, ReadError};
use std::time::{Duration, Instant};
use visibility_core::Camera;

struct Course;

impl CollisionWorld for Course {
    fn state_at(&self, x: i32, y: i32, z: i32) -> Option<StateId> {
        match [x, y, z] {
            [-2, 8, 0] => Some(StateId::stone_slab(false)),
            [-3, 8, 0] => StateId::default_for(block::STONE),
            [3, 8..=12, 0] => StateId::default_for(block::WATER),
            [8, 8, 0] => StateId::default_for(block::DOOR),
            [8, 9, 0] => None,
            _ => Some(StateId::AIR),
        }
    }
    fn object_at(&self, cell: Cell) -> Option<Object> {
        simulation::object_at(cell, |[x, y, z]| {
            self.state_at(x, y, z).ok_or(ReadError::Unavailable)
        })
        .ok()
    }
    fn block_at(&self, x: i32, y: i32, z: i32) -> BlockId {
        self.state_at(x, y, z).map_or(block::AIR, StateId::block)
    }
}

fn glide(fps: u32) -> (Vec3, Vec3) {
    let mut camera = Camera::new(Vec3::Y * 1200., 0., -0.25);
    let mut motion = Movement::Glide(Elytra::open(&camera, camera.forward() * 18.));
    let mut speed = Vec3::ZERO;
    for frame in 0..2 * fps {
        if frame == fps / 2 {
            camera.pitch = 0.25;
        }
        speed = motion.advance(&mut camera, Vec3::ZERO, 8., false, 1. / fps as f32, &Course);
    }
    (camera.position, speed)
}

fn run(inspect: bool) -> Result<(), String> {
    let (pos, speed) = glide(30);
    let (fast_pos, fast_speed) = glide(120);
    if inspect {
        println!("30fps position={pos:?} velocity={speed:?}");
        println!("120fps position={fast_pos:?} velocity={fast_speed:?}");
    }
    if !pos.is_finite()
        || !speed.is_finite()
        || pos.z >= -10.
        || !(pos.distance(fast_pos) < 0.001 && speed.distance(fast_speed) < 0.001)
    {
        return Err(format!(
            "两秒滑翔位置或速度不一致：30 FPS {pos:?} {speed:?}，120 FPS {fast_pos:?} {fast_speed:?}"
        ));
    }
    let mut camera = Camera::new(Vec3::new(-1.5, 9., 0.5), 0., 0.);
    let mut motion = Movement::Glide(Elytra::open(&camera, Vec3::NEG_Y * 8.));
    for (case, axes, dt, expected) in [
        ("slab", Vec3::ZERO, 0.1, 8.5),
        ("step", Vec3::NEG_X, 0.2, 9.),
    ] {
        motion.advance(&mut camera, axes, 8., false, dt, &Course);
        let feet = motion.body(&Course, camera.position).feet;
        if inspect {
            println!("{case} mode={} feet={feet:?}", motion.label());
        }
        if !matches!(&motion,Movement::Walk(w) if w.is_grounded())
            || (feet.y - expected).abs() > 0.001
        {
            return Err(format!(
                "{case} 期望站立高度 {expected}，实际 {} {feet:?}",
                motion.label()
            ));
        }
    }
    let now = Instant::now();
    motion.tap_space(&mut camera, now);
    motion.tap_space(&mut camera, now + Duration::from_millis(250));
    if !matches!(motion, Movement::Free) {
        return Err("250ms 双击未进入自由飞行".into());
    }
    let mut camera = Camera::new(Vec3::new(3.5, 10., 0.5), 0., 0.);
    let mut motion = Movement::Glide(Elytra::open(&camera, Vec3::ZERO));
    motion.advance(&mut camera, Vec3::ZERO, 8., false, 0.05, &Course);
    let start = motion.body(&Course, camera.position).feet.y;
    motion.advance(&mut camera, Vec3::Y, 8., false, 0.5, &Course);
    let up = motion.body(&Course, camera.position).feet.y;
    motion.advance(&mut camera, Vec3::NEG_Y, 8., false, 1., &Course);
    let down = motion.body(&Course, camera.position).feet.y;
    if inspect {
        println!(
            "water mode={} start={start} up={up} down={down}",
            motion.label()
        );
    }
    if motion.label() != "SWIM" || !(up > start && down < start) {
        return Err(format!(
            "入水、上浮或下潜异常：{} {start} → {up} → {down}",
            motion.label()
        ));
    }
    if Course.object_at([8, 8, 0]).is_some() || !occupied(&Course, Vec3::new(8.5, 8., 0.65), 0.6) {
        return Err("缺少上半部的门未保守阻挡玩家".into());
    }
    Ok(())
}

const HELP: &str = "固定体素玩家运动工位
  cargo run -p movement -- check
  cargo run -p movement -- inspect course";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            run(false)?;
            println!("通过：30/120 FPS 滑翔、半砖着陆与抬脚、双击、游泳和缺失成员");
        }
        [cmd, scene] if cmd == "inspect" && scene == "course" => run(true)?,
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}")),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    run(false).unwrap();
}
