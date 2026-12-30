use crate::{rigid, sweep};
use mc_view::{capture, run_window};

const HELP: &str = "\
collision: 连续碰撞与刚体模拟对照

用法:
  collision check             核对扫掠和刚体模拟，必检项不符即停止
                              LIMIT 表示诊断目标未达标，CONTROL 是故意关闭 CCD 的负对照
  collision <view|inspect|capture> [选项]
  collision inspect --case wall --at 0.25
  collision view --case upper --step 31
  collision capture --case spin --step 60
  collision view --case voxel
  collision inspect --case voxel-missing --step 59

画布选项:
  --width <px> / --height <px>  画布分辨率（默认 1120x680）
  --output <路径>         capture 的输出 PNG 路径

刚体回放选项（view / inspect / capture）:
  --case <名称>           刚体预设，固定 60 Hz，加载后暂停
                          voxel / voxel-open / voxel-missing 对照石墙、空气、缺段
                          voxel-slab / voxel-upper 对照下、上半砖
  --step <整数>           记录步号，0 是初态；缺段只记录到首个未就绪步之前
  --camera <yaw,pitch,span,x,y,z>  环绕角度、视野跨度和目标点，单位为度、格
  窗口: Space 播放/暂停，Shift+Space 倒放，左右单步，上下变速，H 首次冲量
        左键拖动或 IJKL 环绕，滚轮缩放，WASD 移动，Q/E 降低/升高，F 聚焦
        Tab 换刚体预设，R 重置，P 打印重放命令

单箱扫掠选项（view / inspect / capture）:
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
            println!(
                "  扫掠: {}\n  刚体: {}",
                sweep::case_names(),
                rigid::case_names()
            );
        }
        "check" if opts.is_empty() => {
            sweep::check()?;
            rigid::check()?;
        }
        "check" => return Err("固定对照不接受参数，请运行 `collision check`".into()),
        "view" if uses_rigid(opts) => {
            let (panel, frame) = rigid::parse(opts)?;
            run_window(panel, frame.width, frame.height)?;
        }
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

fn uses_rigid(args: &[String]) -> bool {
    args.chunks_exact(2)
        .any(|p| p[0] == "--case" && rigid::is_case(&p[1]))
}

pub(crate) fn cmd_inspect(args: &[String]) -> Result<String, String> {
    if uses_rigid(args) {
        return Ok(rigid::parse(args)?.0.report());
    }
    let (panel, _) = sweep::parse(args)?;
    Ok(panel.report())
}

pub(crate) fn cmd_capture(args: &[String]) -> Result<(), String> {
    if uses_rigid(args) {
        let (panel, frame) = rigid::parse(args)?;
        let path = format!("captures/factory/rigid/{}-{}.png", panel.name(), panel.step);
        return capture(&panel, frame, path);
    }
    let (panel, frame) = sweep::parse(args)?;
    capture(
        &panel,
        frame,
        format!("captures/factory/collision-{}.png", panel.name()),
    )
}
