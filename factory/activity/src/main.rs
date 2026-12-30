mod check;
mod experiment;
mod panel;
mod session;
#[cfg(test)]
mod tests;

use experiment::{Case, END, Inputs, START};
use mc_activity::ChunkPos;
use mc_view::{FrameOpts, capture, run_window};
use session::Session;

const HELP: &str = "\
activity: 早期区块更新范围模型与熔炉对照（不含自动唤醒）

  activity check                         逐步核对固定场景，首次偏差即停止
  activity inspect --case trip --step 1070
  activity capture --step 1100 --output captures/range.png
  activity view                          暂停在初态

  --case range|trip    定点实验（默认）或行走、撤销指定与缺页回放
  --step 1000..1200    1000 是初态；inspect / capture 默认 1100
  --width / --height   窗口与 PNG 尺寸，默认 1120x680

仅 range 可调（坐标和半径单位为区块）：
  --player X,Z         各轴 -8..8
  --full-radius 0..10  玩家完整页请求半径（默认 6）
  --radius 0..10       玩家更新半径
  --pin on|off         B 额外指定（默认 on）
  --ready on|off       B 请求后数据就绪（默认 on）

Tab 换场景，Space 播放/暂停，左右或滚轮单步（Shift + 左右 20 步），Home/End 首尾，P 打印重放命令。
range：WASD 移动玩家，B 切换指定，M 切换就绪，[] 改更新半径，-/+ 改完整半径。
改条件会从初态重算，停在原步号。R 恢复默认条件，Esc 退出。";

fn parse(cmd: &str, args: &[String]) -> Result<(Session, FrameOpts), String> {
    let mut case = "range";
    let mut step = if cmd == "view" { START } else { 1100 };
    let mut frame = FrameOpts::default();
    let mut overrides = None;
    for pair in args.chunks(2) {
        let flag = pair[0].as_str();
        let v = pair
            .get(1)
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("选项 `{flag}` 缺少参数"))?;
        match flag {
            "--case" => case = v,
            "--step" => {
                step = v
                    .parse()
                    .ok()
                    .filter(|s| (START..=END).contains(s))
                    .ok_or("--step 需要 1000..1200 的整数")?
            }
            "--width" | "--height" if cmd != "inspect" => frame.set(flag, v)?,
            "--output" if cmd == "capture" => frame.set(flag, v)?,
            _ => {
                let inputs = overrides.get_or_insert_with(Inputs::default);
                let toggle = || match v.as_str() {
                    "on" => Ok(true),
                    "off" => Ok(false),
                    _ => Err(format!("{flag} 需要 on 或 off")),
                };
                let radius = || {
                    v.parse::<u16>()
                        .ok()
                        .filter(|r| *r <= 10)
                        .ok_or_else(|| format!("{flag} 需要 0..10 的整数"))
                };
                match flag {
                    "--player" => {
                        let coord = |s: &str| {
                            s.parse()
                                .ok()
                                .filter(|x| (-8..=8).contains(x))
                                .ok_or("--player 需要 X,Z，各轴 -8..8")
                        };
                        let (x, z) = v.split_once(',').ok_or("--player 需要 X,Z")?;
                        inputs.player = ChunkPos::new(coord(x)?, coord(z)?);
                    }
                    "--radius" => inputs.radius = radius()?,
                    "--full-radius" => inputs.full_radius = radius()?,
                    "--pin" => inputs.pin = toggle()?,
                    "--ready" => inputs.ready = toggle()?,
                    _ => return Err(format!("`{cmd}` 不支持 `{flag}`，请运行 activity help")),
                }
            }
        }
    }
    let case = match (case, overrides) {
        ("range", inputs) => Case::Range(inputs.unwrap_or_default()),
        ("trip", None) => Case::Trip,
        ("trip", Some(_)) => return Err("trip 使用固定输入，调整范围请用 --case range".into()),
        _ => return Err(format!("未知场景 `{case}`，可选 range、trip")),
    };
    Ok((Session::new(case, step), frame))
}

fn run(args: &[String]) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" | "--help" | "-h" => println!("{HELP}"),
        "check" if args.len() == 1 => check::run()?,
        "check" => return Err("固定对照不接受参数，请运行 activity check".into()),
        "inspect" | "capture" | "view" => {
            let (session, frame) = parse(cmd, &args[1..])?;
            match cmd {
                "inspect" => print!("{}", session.report()),
                "capture" => {
                    let path = format!(
                        "captures/factory/activity/{}-{}.png",
                        session.name(),
                        session.step
                    );
                    capture(&session, frame, path)?;
                }
                _ => run_window(session, frame.width, frame.height)?,
            }
        }
        _ => return Err(format!("未知命令 `{cmd}`，请运行 activity help")),
    }
    Ok(())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    if let Err(error) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("activity error: {error}");
        std::process::exit(1);
    }
}
