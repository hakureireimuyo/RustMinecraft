mod arena;
mod check;
mod measure;
mod replay;
mod scene;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let help = "固定场景近景建网工位
  cargo run --release -p meshing -- check
  cargo run --release -p meshing -- inspect surface [--out metrics/meshing/surface.csv]
  cargo run --release -p meshing -- inspect replay [--out metrics/meshing/replay.csv]";
    match args.as_slice() {
        [] => println!("{help}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{help}"),
        [cmd] if cmd == "check" => {
            check::run()?;
            replay::run()?;
            println!("通过：段边界、对角 AO、八个地形点、批量编辑、四种策略逐帧对照和失败回收");
        }
        [cmd, case, rest @ ..] if cmd == "inspect" => {
            let path = match rest {
                [] => None,
                [flag, path] if flag == "--out" => Some(std::path::Path::new(path)),
                _ => return Err(format!("参数错误。\n{help}")),
            };
            let report = match case.as_str() {
                "surface" => check::run()?,
                "replay" => replay::run()?,
                _ => return Err(format!("未知场景 {case}。\n{help}")),
            };
            if let Some(path) = path {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("无法创建 {}：{e}", parent.display()))?;
                }
                std::fs::write(path, report)
                    .map_err(|e| format!("无法写入 {}：{e}", path.display()))?;
                println!("已写入 {}", path.display());
            } else {
                print!("{report}");
            }
        }
        _ => return Err(format!("未知命令或参数。\n{help}")),
    }
    Ok(())
}
