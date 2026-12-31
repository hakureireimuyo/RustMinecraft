use content::block::{self, StateId};
use glam::{Quat, Vec3};
use interaction_core::{Controls, target};
use simulation::{Cell, Object, ReadError, object_at};

fn read(cell: Cell) -> Result<StateId, ReadError> {
    let id = match cell {
        [2, 15, 2] => block::DOOR,
        [2, 16, 2] => return Ok(StateId::default_for(block::DOOR).unwrap().members()[0].1),
        [-2, 8, 0] => block::WATER,
        [-3, 8, 0] => return Ok(StateId::stone_slab(false)),
        [-4, 8, 0] | [-4, 8, 1] | [6, 8, 2] => block::STONE,
        [-2, 8, 1] => return Err(ReadError::Unavailable),
        _ => block::AIR,
    };
    Ok(StateId::default_for(id).unwrap())
}

fn check_overrides(door: Object, inspect: bool) -> Result<(), String> {
    let mut controls = Controls::default();
    controls.pose_node(door, "panel", Quat::IDENTITY, Vec3::ZERO, Some(0.4))?;
    if controls
        .poses()
        .get(&(door.root, door.state, 0))
        .and_then(|p| p.emission)
        != Some(0.4)
    {
        return Err("门板动作未绑定到根格".into());
    }
    let torch = Object {
        root: [-4, 6, 3],
        state: StateId::default_for(block::TORCH).unwrap(),
    };
    let lamp = |c: &Controls| c.light(torch.root, torch.state, 0);
    let (rest, _) = lamp(&controls).ok_or("默认火把缺少光源")?;
    controls.pose_node(torch, "body", Quat::IDENTITY, Vec3::Y * 0.05, None)?;
    controls.set_model_light(torch, "flame", 0.25)?;
    let (moved, gain) = lamp(&controls).ok_or("动作后火把光源消失")?;
    if inspect {
        println!("torch rest={rest:?} moved={moved:?} intensity={gain}");
    }
    if moved.distance(rest + Vec3::Y * 0.05) > 1e-5 || gain != 0.25 {
        return Err(format!("光源未跟随火把：{rest:?} → {moved:?}，强度 {gain}"));
    }
    let saved = controls.clone();
    if controls
        .pose_node(torch, "body", Quat::IDENTITY, Vec3::X, None)
        .is_ok()
        || controls.set_model_light(torch, "flame", f32::NAN).is_ok()
        || saved != controls
    {
        return Err("越界动作或无效强度改变了控制表".into());
    }
    controls.clear_model_controls(torch.root);
    if lamp(&controls).map(|(pos, _)| pos) != Some(rest) || controls.poses().len() != 1 {
        return Err("清除火把动作后未恢复灯位，或误删了门板动作".into());
    }
    Ok(())
}

fn run(inspect: bool) -> Result<(), String> {
    let at = |cell| object_at(cell, read).ok();
    let origin = Vec3::new(-1., 8.25, 0.5);
    for (name, eye, dir, water, expected) in [
        ("water", origin, Vec3::NEG_X, true, Some([-2, 8, 0])),
        ("slab", origin, Vec3::NEG_X, false, Some([-3, 8, 0])),
        (
            "above",
            origin + 0.5 * Vec3::Y,
            Vec3::NEG_X,
            false,
            Some([-4, 8, 0]),
        ),
        ("unknown", origin + Vec3::Z, Vec3::NEG_X, false, None),
        (
            "reach",
            Vec3::new(0., 8.5, 2.5),
            Vec3::X,
            false,
            Some([6, 8, 2]),
        ),
        ("beyond", Vec3::new(-0.1, 8.5, 2.5), Vec3::X, false, None),
        ("zero", origin, Vec3::ZERO, false, None),
    ] {
        let hit = target(eye, dir, water, 64, at);
        if inspect {
            println!("{name} hit={hit:?}");
        }
        if hit.map(|h| h.cell) != expected
            || hit.is_some_and(|h| h.normal != (-dir).as_ivec3().to_array())
        {
            return Err(format!("{name} 期望 {expected:?}，实际 {hit:?}"));
        }
    }
    let door =
        target(Vec3::new(2.5, 16.5, 0.5), Vec3::Z, false, 64, at).ok_or("射线未命中门上半格")?;
    if inspect {
        println!("door hit={door:?}");
    }
    if door.cell != [2, 16, 2] || door.object.root != [2, 15, 2] || door.normal != [0, 0, -1] {
        return Err(format!("跨段门命中格、根格或法线错误 {door:?}"));
    }
    check_overrides(door.object, inspect)
}

const HELP: &str = "方块拾取与模型动作工位
  cargo run -p interaction -- check
  cargo run -p interaction -- inspect objects";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            run(false)?;
            println!("通过：半砖、水、缺页、射程、跨段门、火把随动和非法输入回退");
        }
        [cmd, scene] if cmd == "inspect" && scene == "objects" => run(true)?,
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}")),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    run(false).unwrap();
}
