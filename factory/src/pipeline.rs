//! Route commands before parsing domain-specific options. Only the output surface is shared.

use std::path::PathBuf;

use mc_nature::DAY_CYCLE_SECONDS;

use crate::view::Panel;
use crate::workstation::{AnyChannel, KNOBS, StationId, Workbench};
use crate::{collision, lighting};

pub const HELP: &str = "\
mc-factory: 自然场、连续碰撞与体素光照研究工位

用法:
  mc-factory stations
  mc-factory <view|inspect|capture> [foundation|dynamic|terrain|collision|lighting] [选项]
  mc-factory check collision             逐一核对固定场景，首次偏差即停止
  mc-factory inspect collision --case wall --at 0.25
  mc-factory check lighting              核对工厂光照核心的三维帧和逐射线结果
  mc-factory view lighting --scene atrium
  mc-factory capture lighting --scene cave --channel local
  mc-factory capture lighting --scene atrium --channel voxel-reads
  mc-factory inspect lighting --scene walls --width 1920 --height 1080
  mc-factory inspect lighting --scene walls --without local-filter
  mc-factory inspect lighting --scene atrium --precheck audit
  mc-factory inspect lighting --scene atrium --path-tiles all
  mc-factory bench lighting --scene atrium --refresh every --samples 15
  mc-factory bench lighting --scene atrium --without local-occlusion
  mc-factory inspect lighting --case walls --ray 0
  mc-factory bench lighting --case sun-up --samples 15

光照工位（独立三维渲染，只有 view 需要桌面）:
  --scene <名称>          atrium（默认）、courtyard、walls、cave
  --width / --height      单边 16..4096 像素，默认 640x360
  --time <秒>             当天时刻 0..86400，默认按场景设置
  --channel <名称>        view / capture: final、ambient、direct、local、shadow、transmission、emission
                          局部光热力图: candidates、dda、voxel-reads（仅最近不透明面）
  --local-layout / --sun-layout  各自指定 linear、brick、morton
  --precheck audit        仅 inspect 三维完整局部光：逐射线核对三维占用预判，不跳过原 DDA
  --path-tiles 2|4|8|all  仅 inspect 三维完整局部光：沿真实 DDA 统计空区潜力，与 --precheck 互斥
  --without <环节>        局部光三选一: local-filter（去玻璃过滤）、local-occlusion（去全部遮挡）、local（去局部受光）
                          可另加 --without shadow、sun-filter 或 post（inspect 无 post）
  --refresh cached|every  bench 静态阴影预热后复用（默认）或每帧重绘
  窗口: Tab 换场景，方括号换通道，左右改时刻，V 轮换四种局部光模式，L/S/G/O 切换各环节，P 打印重放命令
  --case <名称|all>       inspect / bench 改跑独立射线诊断，不与三维参数混用
  --ray <编号>            inspect 指定单个 --case 中的一条射线，输出逐格地址
  --samples <次数>        bench 每轮计时次数，1..100（默认 15，三轮；需要时间戳）

画布选项:
  --width <px> / --height <px>  画布分辨率（默认 1120x680）
  --output <路径>         capture 的输出 PNG 路径

碰撞工位:
  --case <名称>           固定场景（默认 wall；用 stations 列出）
  --start <x,y,z>         箱体中心起点，单位为格
  --delta <x,y,z>         整段非零位移，单位为格；起点和位移各分量限 ±1024
  --side <格>             箱体边长，1/16..16
  --at <t>                只读探针在原始轨迹上的位置，0..1（默认 0）
  窗口: Tab 换场景，Space 播放，左右步进，H 跳到首次接触，上下改高度，R 重置，P 打印重放命令

自然场工位:
  --seed <u32>            世界种子（默认 42）
  --center <x,z>          限定空间观测中心（默认 0,0）
  --extent <米>           限定空间半边长（默认 16384）
  --resolution <点数>     空间网格单边采样点数（默认 192）
  --at <x,z>              单点因果探针世界坐标（默认取窗口中心）
  --channel <名称>        指定观测通道（可用 `stations` 列出全部通道）
  --time <秒>             当天时刻 0..86400（默认 21600 正午）
  --day <天>              季节累计日（32 天一年，默认 0）
  --diff                  输出/渲染试调参数相对代码基线的差值场 Δ
  --set <key=value>       临时试调参数或动态干预项（可重复传入）
";

pub fn run(args: &[String]) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        "stations" => {
            cmd_stations();
            Ok(())
        }
        "check" if args.len() == 2 && args[1] == "collision" => collision::check(),
        "check" if args.len() == 2 && args[1] == "lighting" => lighting::check(),
        "check" => Err("固定对照不接受参数覆盖，请运行 `mc-factory check collision` 或 `mc-factory check lighting`".into()),
        "bench" if args.get(1).is_some_and(|s| s == "lighting") => lighting::bench(&args[2..]),
        "view" => cmd_view(&args[1..]),
        "inspect" => {
            let report = cmd_inspect(&args[1..])?;
            print!("{report}");
            Ok(())
        }
        "capture" => cmd_capture(&args[1..]),
        other => Err(format!(
            "未知命令 `{other}`；运行 `mc-factory help` 查看用法"
        )),
    }
}

struct StationOpts {
    station: StationId,
    seed: u32,
    center: (f32, f32),
    extent: f32,
    resolution: usize,
    probe_at: Option<(f32, f32)>,
    channel: Option<String>,
    time: f32,
    day: f32,
    diff: bool,
    sets: Vec<String>,
    frame: FrameOpts,
}

pub(crate) struct FrameOpts {
    pub width: u32,
    pub height: u32,
    pub output: Option<PathBuf>,
}

impl Default for FrameOpts {
    fn default() -> Self {
        Self {
            width: 1120,
            height: 680,
            output: None,
        }
    }
}

impl FrameOpts {
    pub fn set(&mut self, flag: &str, value: &str) -> Result<(), String> {
        match flag {
            "--width" => {
                self.width = value
                    .parse::<u32>()
                    .map_err(|_| "--width 需要像素整数")?
                    .clamp(640, 4096)
            }
            "--height" => {
                self.height = value
                    .parse::<u32>()
                    .map_err(|_| "--height 需要像素整数")?
                    .clamp(420, 4096)
            }
            "--output" => self.output = Some(PathBuf::from(value)),
            _ => {
                return Err(format!(
                    "未知选项 `{flag}`；运行 `mc-factory help` 查看说明"
                ));
            }
        }
        Ok(())
    }
}

fn parse_pair(s: &str, flag: &str) -> Result<(f32, f32), String> {
    let (a, b) = s
        .split_once(',')
        .ok_or_else(|| format!("{flag} 需要 `x,z` 格式，收到 `{s}`"))?;
    let x: f32 = a.parse().map_err(|_| format!("{flag} X 坐标非法: `{a}`"))?;
    let z: f32 = b.parse().map_err(|_| format!("{flag} Z 坐标非法: `{b}`"))?;
    Ok((x, z))
}

fn parse_station_opts(args: &[String]) -> Result<StationOpts, String> {
    let mut station = StationId::Foundation;
    let mut idx = 0;
    if let Some(first) = args.first()
        && !first.starts_with("--")
    {
        station = StationId::parse(first)?;
        idx = 1;
    }
    let mut opts = StationOpts {
        station,
        seed: 42,
        center: (0.0, 0.0),
        extent: 16_384.0,
        resolution: 192,
        probe_at: None,
        channel: None,
        time: 21_600.0,
        day: 0.0,
        diff: false,
        sets: Vec::new(),
        frame: FrameOpts::default(),
    };

    while idx < args.len() {
        let flag = args[idx].as_str();
        let next = |i: &mut usize| -> Result<&str, String> {
            *i += 1;
            args.get(*i)
                .map(String::as_str)
                .ok_or_else(|| format!("选项 `{flag}` 缺少参数"))
        };
        match flag {
            "--seed" => {
                opts.seed = next(&mut idx)?
                    .parse()
                    .map_err(|_| "--seed 需要 32 位无符号整数".to_string())?;
            }
            "--center" => opts.center = parse_pair(next(&mut idx)?, "--center")?,
            "--extent" => {
                opts.extent = next(&mut idx)?
                    .parse::<f32>()
                    .map_err(|_| "--extent 需要正浮点数".to_string())?;
                if opts.extent <= 0.0 || !opts.extent.is_finite() {
                    return Err("--extent 必须为有限正数".into());
                }
            }
            "--resolution" => {
                opts.resolution = next(&mut idx)?
                    .parse::<usize>()
                    .map_err(|_| "--resolution 需要 >= 2 的整数".to_string())?;
                if opts.resolution < 2 || opts.resolution > 2048 {
                    return Err("--resolution 范围需在 2..=2048".into());
                }
            }
            "--at" => opts.probe_at = Some(parse_pair(next(&mut idx)?, "--at")?),
            "--channel" => opts.channel = Some(next(&mut idx)?.to_owned()),
            "--time" => {
                opts.time = next(&mut idx)?
                    .parse()
                    .map_err(|_| "--time 需要秒数".to_string())?;
            }
            "--day" => {
                opts.day = next(&mut idx)?
                    .parse()
                    .map_err(|_| "--day 需要天数".to_string())?;
            }
            "--diff" => opts.diff = true,
            "--set" => opts.sets.push(next(&mut idx)?.to_owned()),
            "--width" | "--height" | "--output" => opts.frame.set(flag, next(&mut idx)?)?,
            other => {
                return Err(format!(
                    "未知选项 `{other}`；运行 `mc-factory help` 查看说明"
                ));
            }
        }
        idx += 1;
    }
    Ok(opts)
}

fn build_workbench(opts: &StationOpts) -> Result<Workbench, String> {
    let mut bench = Workbench::new(opts.seed, opts.station);
    bench.domain =
        mc_nature::BoundedDomain::new(opts.center.0, opts.center.1, opts.extent, opts.resolution);
    bench.elapsed_seconds = opts.day * DAY_CYCLE_SECONDS + opts.time;
    bench.diff_mode = opts.diff;
    if let Some((px, pz)) = opts.probe_at {
        let nx = ((px - opts.center.0) / opts.extent * 0.5 + 0.5).clamp(0.0, 1.0);
        let nz = ((pz - opts.center.1) / opts.extent * 0.5 + 0.5).clamp(0.0, 1.0);
        bench.cursor_norm = (nx, nz);
    }
    if let Some(ch_name) = &opts.channel {
        let ch = AnyChannel::parse(opts.station, ch_name)?;
        let list = bench.channels();
        if let Some(pos) = list.iter().position(|&c| c == ch) {
            bench.channel_index = pos;
        }
    }
    for kv in &opts.sets {
        bench.apply_kv(kv)?;
    }
    Ok(bench)
}

fn cmd_stations() {
    println!("=== MC-FACTORY OBSERVATION STATIONS ===");
    for st in StationId::ALL {
        let chs: Vec<&str> = AnyChannel::for_station(st)
            .iter()
            .map(|c| c.name())
            .collect();
        let knobs: Vec<&str> = KNOBS
            .iter()
            .filter(|k| k.station == st)
            .map(|k| k.key)
            .collect();
        println!("\n[station: {}]", st.name());
        println!("  channels ({}): {}", chs.len(), chs.join(", "));
        if !knobs.is_empty() {
            println!("  knobs    ({}): {}", knobs.len(), knobs.join(", "));
        }
    }
    println!(
        "\n[station: collision]\n  cases: {}\n  check: mc-factory check collision",
        collision::case_names()
    );
    println!(
        "\n[station: lighting]\n  scenes: {}\n  channels: {}\n  ray cases: {}\n  commands: view / capture / inspect / bench / check lighting",
        lighting::frame::SCENES.join(", "),
        lighting::frame::CHANNELS.join(", "),
        lighting::CASES.join(", ")
    );
}

fn collision_args(args: &[String]) -> Option<&[String]> {
    let (name, rest) = args.split_first()?;
    name.eq_ignore_ascii_case("collision").then_some(rest)
}

fn cmd_view(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|s| s == "lighting") {
        return lighting::frame::view(&args[1..]);
    }
    if let Some(args) = collision_args(args) {
        let (panel, frame) = collision::parse(args)?;
        return crate::view::run_window(panel, frame.width, frame.height);
    }
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts)?;
    crate::view::run_window(bench, opts.frame.width, opts.frame.height)
}

pub fn cmd_inspect(args: &[String]) -> Result<String, String> {
    if args.first().is_some_and(|s| s == "lighting") {
        return lighting::inspect(&args[1..]);
    }
    if let Some(args) = collision_args(args) {
        let (panel, _) = collision::parse(args)?;
        return Ok(panel.report());
    }
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts)?;
    let mut out = String::new();
    let (px, pz) = opts.probe_at.unwrap_or(opts.center);

    out.push_str(&format!(
        "=== FACTORY INSPECT [{}] ===\n",
        bench.station.name()
    ));
    for line in bench.probe_lines(px, pz) {
        out.push_str(&format!("  {line}\n"));
    }
    out.push_str(&format!(
        "\n--- BOUNDED DOMAIN ({:+.0}, {:+.0}) +- {:.0}m ({}x{}, step {:.1}m){} ---\n",
        bench.domain.center_x,
        bench.domain.center_z,
        bench.domain.half_extent,
        bench.domain.resolution,
        bench.domain.resolution,
        bench.domain.step(),
        if bench.diff_mode {
            " [DELTA ACTIVE - BASELINE]"
        } else {
            ""
        }
    ));
    out.push_str(
        "  CHANNEL                  MIN       P10       P50       P90       MAX      MEAN\n",
    );
    for ch in bench.channels() {
        let grid = if bench.diff_mode {
            bench
                .eval_model_grid(&bench.active, ch)
                .diff(&bench.eval_model_grid(&bench.baseline, ch))
        } else {
            bench.eval_model_grid(&bench.active, ch)
        };
        let s = grid.stats();
        out.push_str(&format!(
            "  {:20} {:+9.3} {:+9.3} {:+9.3} {:+9.3} {:+9.3} {:+9.3}\n",
            ch.name(),
            s.min,
            s.p10,
            s.p50,
            s.p90,
            s.max,
            s.mean
        ));
    }
    Ok(out)
}

pub fn cmd_capture(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|s| s == "lighting") {
        return lighting::frame::capture(&args[1..]);
    }
    if let Some(args) = collision_args(args) {
        let (panel, frame) = collision::parse(args)?;
        return capture(&panel, frame, format!("collision-{}", panel.name()));
    }
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts)?;
    let name = format!(
        "{}-{}{}",
        bench.station.name(),
        bench.current_channel().name(),
        if bench.diff_mode { "-diff" } else { "" }
    );
    capture(&bench, opts.frame, name)
}

fn capture(panel: &impl Panel, opts: FrameOpts, name: String) -> Result<(), String> {
    let pixels = panel.draw(opts.width, opts.height);
    save_pixels(pixels, opts, name)
}

pub(crate) fn save_pixels(pixels: Vec<u8>, opts: FrameOpts, name: String) -> Result<(), String> {
    let out_path = opts
        .output
        .unwrap_or_else(|| PathBuf::from(format!("captures/factory/{name}.png")));
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建输出目录 {}: {e}", parent.display()))?;
    }
    let img = image::RgbaImage::from_raw(opts.width, opts.height, pixels)
        .ok_or_else(|| "仪表盘像素缓冲尺寸不匹配".to_string())?;
    img.save_with_format(&out_path, image::ImageFormat::Png)
        .map_err(|e| format!("写入 PNG {} 失败: {e}", out_path.display()))?;
    println!(
        "captured {} ({}x{}, {name})",
        out_path.display(),
        opts.width,
        opts.height,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_and_capture_expose_causal_chain_and_parameter_delta() {
        let report = cmd_inspect(&[
            "foundation".into(),
            "--resolution".into(),
            "17".into(),
            "--diff".into(),
            "--set".into(),
            "rain_shadow_loss=0.50".into(),
        ])
        .unwrap();
        assert!(report.contains("DELTA ACTIVE - BASELINE"));
        assert!(report.contains("rainfall"));

        let png = std::env::temp_dir().join(format!("mc-factory-cap-{}.png", std::process::id()));
        cmd_capture(&[
            "dynamic".into(),
            "--channel".into(),
            "low_stratus".into(),
            "--resolution".into(),
            "32".into(),
            "--output".into(),
            png.to_string_lossy().into_owned(),
        ])
        .unwrap();
        assert!(png.is_file());
        let _ = std::fs::remove_file(png);
    }
}
