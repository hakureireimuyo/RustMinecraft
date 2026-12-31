mod live;
mod panel;
mod platform;

use panel::Panel3d;
use view::FrameOpts;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "独立体素空间工位
  cargo run -p voxel-spaces -- check
  cargo run -p voxel-spaces -- inspect platform
  cargo run -p voxel-spaces -- view platform [--step 3]
  cargo run -p voxel-spaces -- capture platform [--step 3] [--output captures/platform.png]
  cargo run -p voxel-spaces -- view live [--ms 2500]
  cargo run -p voxel-spaces -- capture live [--ms 2500] [--output captures/live.png]
  cargo run -p voxel-spaces -- inspect live
  cargo run -p voxel-spaces -- capture edited
  platform  --step 0..6  左右键切换阶段，Home / End 首尾，左键拖动环绕
  live  默认预览选区，--ms 指定组装后经过的毫秒数。中键拖动环绕，空格暂停，右方向键单步
    A 设锚点，左键设对角，↑↓ 改高度，右键增减整件，Enter 组装，C 取消，D 归位解组
    1..5 选方块，左键拆，右键放置、开关门或选炉，F 投沙，G 投原木，H 取玻璃，C 关炉面板
  inspect live 与 capture edited 复现固定输入，查看开门、建造及取玻璃后的状态
  滚轮缩放，R 恢复机位，Esc 退出
  --width 1120 --height 680  窗口或 PNG 尺寸";

fn display(cmd: &str, scene: &str, args: &[String]) -> Result<()> {
    let mut frame = FrameOpts::default();
    let mut step = 3;
    let mut millis = None;
    for pair in args.chunks(2) {
        let flag = pair[0].as_str();
        let value = pair
            .get(1)
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("{flag} 缺少参数"))?;
        match flag {
            "--step" if scene == "platform" => {
                step = value.parse().map_err(|_| "--step 需要非负整数")?
            }
            "--ms" if scene == "live" => {
                millis = Some(value.parse().map_err(|_| "--ms 需要非负整数")?)
            }
            "--output" if cmd == "view" => return Err("--output 用于 capture".into()),
            _ => frame.set(flag, value)?,
        }
    }
    if scene == "edited" {
        present(cmd, live::Live::check()?, frame, "edited".to_owned())
    } else if scene == "live" {
        let mut panel = live::Live::new()?;
        let name = if let Some(ms) = millis {
            panel.launch(ms)?;
            format!("live-{ms}")
        } else {
            "live-selection".to_owned()
        };
        present(cmd, panel, frame, name)
    } else {
        let panel = Panel3d::new(platform::run()?, step)?;
        present(cmd, panel, frame, format!("platform-{step}"))
    }
}

fn present(cmd: &str, panel: impl view::Panel, frame: FrameOpts, name: String) -> Result<()> {
    if cmd == "capture" {
        view::capture(
            &panel,
            frame,
            format!("captures/factory/voxel-spaces/{name}.png"),
        )?;
    } else {
        view::run_window(panel, frame.width, frame.height)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            platform::run()?;
            live::Live::check()?;
            println!("通过：组装、独立格网、旋转选取、开门建造、熔炉计时、冲突回滚与解组");
            println!("通过：运动中屏幕选取、开门、拆放、投料、取玻璃与格网隔离");
        }
        [cmd, scene] if cmd == "inspect" && scene == "platform" => platform::run()?.inspect(),
        [cmd, scene] if cmd == "inspect" && scene == "live" => live::Live::check()?.inspect(),
        [cmd, scene, options @ ..] if cmd == "capture" && scene == "edited" => {
            display(cmd, scene, options)?
        }
        [cmd, scene, options @ ..]
            if matches!(cmd.as_str(), "view" | "capture")
                && matches!(scene.as_str(), "platform" | "live") =>
        {
            display(cmd, scene, options)?
        }
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}").into()),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    platform::run().unwrap();
}

#[test]
fn replay_is_read_only_and_seekable() {
    use view::{Input, KeyCode, Panel};
    let mut panel = Panel3d::new(platform::run().unwrap(), 3).unwrap();
    let original = panel.draw(640, 420);
    panel.input(Input::Key(KeyCode::ArrowRight, false)).unwrap();
    assert_ne!(panel.draw(640, 420), original);
    panel.input(Input::Key(KeyCode::ArrowLeft, false)).unwrap();
    panel.input(Input::Scroll(1.)).unwrap();
    assert_ne!(panel.draw(640, 420), original);
    panel.input(Input::Key(KeyCode::KeyR, false)).unwrap();
    assert_eq!(panel.draw(640, 420), original);
    assert!(Panel3d::new(platform::run().unwrap(), 7).is_err());
}
