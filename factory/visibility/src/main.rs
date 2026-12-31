use glam::Vec3;
use visibility_core::{
    Camera,
    frustum::Frustum,
    hiz::{Capture, TILE},
};
const SIZE: (u32, u32) = (257, 193);
const VERSION: u64 = 7;

fn run(inspect: bool) -> Result<(), String> {
    let mut camera = Camera::new(Vec3::ZERO, 0., 0.);
    camera.fov_y = std::f32::consts::FRAC_PI_2;
    let vp = camera.view_proj(SIZE.0 as f32 / SIZE.1 as f32);
    let frustum = Frustum::from_view_proj(vp);
    let wall = vp.project_point3(Vec3::NEG_Z * 8.).z;
    let cols = SIZE.0.div_ceil(TILE);
    let rows = SIZE.1.div_ceil(TILE);
    let capture = || Capture::new(&camera, SIZE, vp, camera.position, VERSION);
    let cases = [
        ("back", [[-1, -1, -33], [1, 1, -31]], true, true),
        ("front", [[-1, -1, -5], [1, 1, -3]], true, false),
        ("edge", [[39, -1, -33], [49, 1, -31]], true, false),
        ("outside", [[60, -1, -33], [64, 1, -31]], false, false),
        ("behind", [[-1, -1, 3], [1, 1, 5]], false, false),
    ];
    if inspect {
        println!("opening,box,in_frustum,hidden,reuse_0.1,reuse_2.0");
    }
    for opening in [false, true] {
        let mut depth = vec![[wall; 2]; (rows * cols) as usize];
        if opening {
            let index = (SIZE.1 / 2 / TILE) * cols + SIZE.0 / 2 / TILE;
            depth[index as usize] = [wall, 1.];
        }
        let boxes = cases.map(|(_, id, _, _)| {
            (
                id,
                Vec3::from_array(id[0].map(|v| v as f32)),
                Vec3::from_array(id[1].map(|v| v as f32)),
            )
        });
        let result = capture().classify(depth, boxes)?;
        let mut changed = camera.clone();
        changed.fov_y *= 0.9;
        if !result.matches(&camera, SIZE, VERSION)
            || result.matches(&changed, SIZE, VERSION)
            || result.matches(&camera, (SIZE.0 + 1, SIZE.1), VERSION)
            || result.matches(&camera, SIZE, VERSION + 1)
        {
            return Err("深度快照未正确绑定投影、视口或几何版本".into());
        }
        for ((name, id, visible, blocked), (_, min, max)) in cases.into_iter().zip(boxes) {
            let inside = frustum.intersects_aabb(min, max);
            let hidden = result.hides(&id, 0.);
            let small = result.hides(&id, result.displacement_squared(Vec3::Y * 0.1));
            let large = result.hides(&id, result.displacement_squared(Vec3::Y * 2.));
            if inspect {
                println!("{opening},{name},{inside},{hidden},{small},{large}");
            }
            let expected = blocked && !opening;
            if inside != visible || hidden != expected || small != expected || large {
                return Err(format!(
                    "opening={opening} {name} 期望视锥 {visible} 遮挡 {expected}，实际 {inside} {hidden}，近移 {small} 远移 {large}"
                ));
            }
        }
    }
    if capture()
        .classify(vec![[wall; 2]; (rows * cols - 1) as usize], [])
        .is_ok()
    {
        return Err("截断的深度数据被接受".into());
    }
    Ok(())
}

const HELP: &str = "相机视锥与分层深度工位
  cargo run -p visibility -- check
  cargo run -p visibility -- inspect wall";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            run(false)?;
            println!("通过：墙面开口、视锥边界、位移复用、投影和几何版本失效");
        }
        [cmd, scene] if cmd == "inspect" && scene == "wall" => run(true)?,
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}")),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    run(false).unwrap();
}
