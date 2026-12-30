use crate::sweep;
use mc_view::{capture, run_window};

const HELP: &str = "\
collision: 连续碰撞对照

用法:
  collision check             逐一核对固定场景，首次偏差即停止
  collision <view|inspect|capture> [选项]
  collision inspect --case wall --at 0.25

画布选项:
  --width <px> / --height <px>  画布分辨率（默认 1120x680）
  --output <路径>         capture 的输出 PNG 路径

碰撞工位:
  --case <名称>           固定场景（默认 wall）
  --start <x,y,z>         箱体中心起点，单位为格
  --delta <x,y,z>         整段非零位移，单位为格；起点和位移各分量限 ±1024
  --side <格>             箱体边长，1/16..16
  --at <t>                只读探针在原始轨迹上的位置，0..1（默认 0）
  窗口: Tab 换场景，Space 播放，左右步进，H 跳到首次接触，上下改高度，R 重置，P 打印重放命令
";

pub fn run(args: &[String]) -> Result<(), String> {
    let mut args = args.iter();
    let cmd = args.next().map(String::as_str).unwrap_or("help");
    let opts = args.as_slice();
    if opts.first().is_some_and(|s| s == "collision") {
        return Err(format!("请去掉工位名，使用 `collision {cmd}` 后直接跟选项"));
    }
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            println!("  --case: {}", sweep::case_names());
        }
        "check" if opts.is_empty() => sweep::check()?,
        "check" => return Err("固定对照不接受参数，请运行 `collision check`".into()),
        "view" => {
            let (panel, frame) = sweep::parse(opts)?;
            run_window(panel, frame.width, frame.height)?;
        }
        "inspect" => print!("{}", cmd_inspect(opts)?),
        "capture" => cmd_capture(opts)?,
        other => {
            return Err(format!(
                "未知命令 `{other}`；运行 `collision help` 查看用法"
            ));
        }
    }
    Ok(())
}

pub(crate) fn cmd_inspect(args: &[String]) -> Result<String, String> {
    let (panel, _) = sweep::parse(args)?;
    Ok(panel.report())
}

pub(crate) fn cmd_capture(args: &[String]) -> Result<(), String> {
    let (panel, frame) = sweep::parse(args)?;
    capture(
        &panel,
        frame,
        format!("captures/factory/collision-{}.png", panel.name()),
    )
}
