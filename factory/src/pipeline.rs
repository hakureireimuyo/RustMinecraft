//! 观测与试调工位命令行：`stations`、`view`、`inspect` 与 `capture`。
//!
//! 只负责把不可见的静态自然场、限定空间动态环境场与下游地形耦合响应摊开观测和局部试调，
//! 不增加额外的二进制零件落盘或自动质检产线。

use std::path::PathBuf;

use mc_nature::DAY_CYCLE_SECONDS;

use crate::canvas::render_dashboard;
use crate::workstation::{AnyChannel, KNOBS, StationId, Workbench};

pub const HELP: &str = "\
mc-factory: 自然基底、限定空间动态环境与地形耦合高倍观测台

用法:
  mc-factory stations
  mc-factory view [<foundation|dynamic|terrain>] [选项]
  mc-factory inspect [<foundation|dynamic|terrain>] [选项]
  mc-factory capture [<foundation|dynamic|terrain>] [选项]

通用选项:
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
  --width <px> / --height <px>  画布分辨率（默认 1120x680）
  --output <路径>         capture 的输出 PNG 路径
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
    width: u32,
    height: u32,
    output: Option<PathBuf>,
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
        width: 1120,
        height: 680,
        output: None,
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
            "--width" => {
                opts.width = next(&mut idx)?
                    .parse::<u32>()
                    .map_err(|_| "--width 需要像素整数".to_string())?
                    .clamp(640, 4096);
            }
            "--height" => {
                opts.height = next(&mut idx)?
                    .parse::<u32>()
                    .map_err(|_| "--height 需要像素整数".to_string())?
                    .clamp(420, 4096);
            }
            "--output" => opts.output = Some(PathBuf::from(next(&mut idx)?)),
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
}

fn cmd_view(args: &[String]) -> Result<(), String> {
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts)?;
    crate::view::run_window(bench, opts.width, opts.height)
}

pub fn cmd_inspect(args: &[String]) -> Result<String, String> {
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
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts)?;
    let pixels = render_dashboard(&bench, opts.width, opts.height);
    let out_path = opts.output.unwrap_or_else(|| {
        PathBuf::from(format!(
            "captures/factory/{}-{}{}.png",
            bench.station.name(),
            bench.current_channel().name(),
            if bench.diff_mode { "-diff" } else { "" }
        ))
    });
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建输出目录 {}: {e}", parent.display()))?;
    }
    let img = image::RgbaImage::from_raw(opts.width, opts.height, pixels)
        .ok_or_else(|| "仪表盘像素缓冲尺寸不匹配".to_string())?;
    img.save_with_format(&out_path, image::ImageFormat::Png)
        .map_err(|e| format!("写入 PNG {} 失败: {e}", out_path.display()))?;
    println!(
        "captured {} ({}x{}, station={}, channel={}, diff={})",
        out_path.display(),
        opts.width,
        opts.height,
        bench.station.name(),
        bench.current_channel().name(),
        bench.diff_mode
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
