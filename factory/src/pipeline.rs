//! 工厂产线命令行：分件工位观测（`stations` / `view` / `inspect` / `capture`）、标准件冲压（`stamp`）与持续版本总装（`check` / `assemble`）。

use std::path::{Path, PathBuf};
use std::process::Command;

use mc_nature::{DAY_CYCLE_SECONDS, DynamicPart, FoundationPart};
use mc_terrain::terrain::{Terrain, TerrainConfig};

use crate::canvas::render_dashboard;
use crate::workstation::{AnyChannel, KNOBS, StationId, Workbench};

pub const HELP: &str = "\
mc-factory: 统一多工位部件母机与持续总装产线

用法:
  mc-factory stations
  mc-factory view [<foundation|dynamic|terrain>] [选项]
  mc-factory inspect [<foundation|dynamic|terrain>] [选项]
  mc-factory capture [<foundation|dynamic|terrain>] [选项]
  mc-factory stamp [<foundation|dynamic|all>] [--set key=val ...]
  mc-factory check
  mc-factory assemble [--pack <PBR目录>] [--output <ZIP路径>]

通用工位选项:
  --seed <u32>            世界种子（默认 42）
  --center <x,z>          限定空间观测中心（默认 0,0）
  --extent <米>           限定空间半边长（默认 16384）
  --resolution <点数>     空间网格单边采样点数（默认 192）
  --at <x,z>              单点因果探针世界坐标（默认取窗口中心）
  --channel <名称>        指定观测通道（可用 `stations` 列出全部通道）
  --time <秒>             当天时刻 0..86400（默认 21600 正午）
  --day <天>              季节累计日（32 天一年，默认 0）
  --diff                  输出/渲染修改前后的逐点差值场 Δ
  --set <key=value>       修改部件参数或动态干预项（可重复传入）
  --width <px> / --height <px>  画布分辨率（默认 1120x680）
  --output <路径>         capture 或 assemble 的输出文件路径
";

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("factory sits under workspace root")
        .to_path_buf()
}

pub fn default_parts_dir() -> PathBuf {
    repo_root().join("assets/parts")
}

pub fn run(args: &[String]) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        "stations" => cmd_stations(&default_parts_dir()),
        "view" => cmd_view(&args[1..], &default_parts_dir()),
        "inspect" => {
            let report = cmd_inspect(&args[1..], &default_parts_dir())?;
            print!("{report}");
            Ok(())
        }
        "capture" => cmd_capture(&args[1..], &default_parts_dir()),
        "stamp" => cmd_stamp(&args[1..], &default_parts_dir()),
        "check" => {
            let summary = cmd_check(&default_parts_dir())?;
            print!("{summary}");
            Ok(())
        }
        "assemble" => cmd_assemble(&args[1..], &default_parts_dir()),
        other => Err(format!(
            "未知工厂命令 `{other}`；运行 `mc-factory help` 查看用法"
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

fn build_workbench(opts: &StationOpts, parts_dir: &Path) -> Result<Workbench, String> {
    let mut bench = Workbench::load_or_default(parts_dir, opts.seed, opts.station)?;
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

fn cmd_stations(parts_dir: &Path) -> Result<(), String> {
    let f_status = if parts_dir.join("foundation.part").exists() {
        let p = FoundationPart::load(&parts_dir.join("foundation.part"))?;
        format!(
            "stamped rev={} digest={:016x} (contract OK)",
            p.revision,
            p.params.digest()
        )
    } else {
        let p = FoundationPart::default();
        format!(
            "baseline rev={} digest={:016x} (not yet stamped)",
            p.revision,
            p.params.digest()
        )
    };
    let d_status = if parts_dir.join("dynamic.part").exists() {
        let p = DynamicPart::load(&parts_dir.join("dynamic.part"))?;
        format!(
            "stamped rev={} digest={:016x} (contract OK)",
            p.revision,
            p.params.digest()
        )
    } else {
        let p = DynamicPart::default();
        format!(
            "baseline rev={} digest={:016x} (not yet stamped)",
            p.revision,
            p.params.digest()
        )
    };

    println!("=== MC-FACTORY WORKSTATIONS & ASSEMBLY STATUS ===");
    println!("  foundation.part : {f_status}");
    println!("  dynamic.part    : {d_status}");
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
    Ok(())
}

fn cmd_view(args: &[String], parts_dir: &Path) -> Result<(), String> {
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts, parts_dir)?;
    crate::view::run_window(bench, parts_dir.to_path_buf(), opts.width, opts.height)
}

pub fn cmd_inspect(args: &[String], parts_dir: &Path) -> Result<String, String> {
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts, parts_dir)?;
    let mut out = String::new();
    let (px, pz) = opts.probe_at.unwrap_or(opts.center);

    out.push_str(&format!(
        "=== FACTORY INSPECT [{}] | contract: {} ===\n",
        bench.station.name(),
        match bench.contract_status() {
            Ok(()) => "PASS".to_string(),
            Err(e) => format!("FAIL ({e})"),
        }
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

pub fn cmd_capture(args: &[String], parts_dir: &Path) -> Result<(), String> {
    let opts = parse_station_opts(args)?;
    let bench = build_workbench(&opts, parts_dir)?;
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

pub fn cmd_stamp(args: &[String], parts_dir: &Path) -> Result<(), String> {
    let target = args.first().map(String::as_str).unwrap_or("all");
    let rest = if args.is_empty() || target.starts_with("--") {
        args
    } else {
        &args[1..]
    };
    let mut sets = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--set" => {
                i += 1;
                let kv = rest
                    .get(i)
                    .ok_or_else(|| "--set 缺少 key=value 参数".to_string())?;
                sets.push(kv.clone());
            }
            other => {
                return Err(format!(
                    "stamp 不支持选项 `{other}`（仅支持 `--set key=val`）"
                ));
            }
        }
        i += 1;
    }

    let mut bench = Workbench::load_or_default(parts_dir, 42, StationId::Foundation)?;
    for kv in &sets {
        bench.apply_kv(kv)?;
    }
    bench.contract_status()?;

    let stamp_f = matches!(target, "all" | "foundation");
    let stamp_d = matches!(target, "all" | "dynamic");
    if !stamp_f && !stamp_d {
        return Err(format!(
            "未知冲压目标 `{target}`；可选：foundation、dynamic、all"
        ));
    }

    if stamp_f {
        bench.station = StationId::Foundation;
        let msg = bench.stamp_current(parts_dir)?;
        println!("{msg} -> {}", parts_dir.join("foundation.part").display());
    }
    if stamp_d {
        bench.station = StationId::Dynamic;
        let msg = bench.stamp_current(parts_dir)?;
        println!("{msg} -> {}", parts_dir.join("dynamic.part").display());
    }
    Ok(())
}

/// 全厂总装契约门禁检查：核验所有标准件及其与下游地形/渲染插槽的兼容性。
pub fn cmd_check(parts_dir: &Path) -> Result<String, String> {
    let f_path = parts_dir.join("foundation.part");
    let f_part = if f_path.exists() {
        FoundationPart::load(&f_path)?
    } else {
        FoundationPart::default()
    };
    f_part.params.validate_contract()?;

    let d_path = parts_dir.join("dynamic.part");
    let d_part = if d_path.exists() {
        DynamicPart::load(&d_path)?
    } else {
        DynamicPart::default()
    };
    d_part.params.validate_contract()?;

    // 核验下游地形与环境耦合插槽：确保当前定型的自然基底与动态部件能正常生成区块和局地环境
    let terrain = Terrain::new(
        TerrainConfig::from_seed(42)
            .with_foundation(f_part.params)
            .with_dynamic(d_part.params),
    );
    let chunk = terrain.generate_surface(mc_terrain::coords::ChunkPos::new(0, 0));
    if chunk.column(0, 0).is_empty() {
        return Err("地形插槽耦合检查失败：原点区块生成出空列".into());
    }
    let env = terrain.environment(0.0, 0.0, 21_600.0);
    let dyn_sample = mc_nature::dynamic::evaluate_with(
        &d_part.params,
        &mc_nature::DynamicOverride::default(),
        mc_nature::AirMode::Auto,
        21_600.0,
        env,
    );
    if !dyn_sample.cloud_cover.is_finite() {
        return Err("动态环境→天空光学插槽耦合检查失败".into());
    }

    Ok(format!(
        "FACTORY ASSEMBLY GATE: PASS\n\
         - foundation : rev={} digest={:016x} ({})\n\
         - dynamic    : rev={} digest={:016x} ({})\n\
         - terrain    : socket coupled OK (origin top={}m)\n\
         - sky-optics : socket coupled OK (noon cover={:.2}, low={:.2}, mid={:.2}, high={:.2})\n",
        f_part.revision,
        f_part.params.digest(),
        if f_path.exists() {
            "assets/parts/foundation.part"
        } else {
            "baseline-fallback"
        },
        d_part.revision,
        d_part.params.digest(),
        if d_path.exists() {
            "assets/parts/dynamic.part"
        } else {
            "baseline-fallback"
        },
        env.elevation,
        dyn_sample.cloud_cover,
        dyn_sample.low_stratus,
        dyn_sample.mid_cumulus,
        dyn_sample.high_cirrus,
    ))
}

fn cmd_assemble(args: &[String], parts_dir: &Path) -> Result<(), String> {
    let summary = cmd_check(parts_dir)?;
    print!("{summary}");

    let root = repo_root();
    let mut packs: Vec<PathBuf> = Vec::new();
    let mut output = root.join("dist/minecraft.zip");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pack" => {
                i += 1;
                let p = args
                    .get(i)
                    .ok_or_else(|| "--pack 缺少目录路径".to_string())?;
                packs.push(PathBuf::from(p));
            }
            "--output" => {
                i += 1;
                let p = args
                    .get(i)
                    .ok_or_else(|| "--output 缺少输出路径".to_string())?;
                output = PathBuf::from(p);
            }
            other => return Err(format!("assemble 未知选项 `{other}`")),
        }
        i += 1;
    }
    if packs.is_empty() {
        packs.push(root.join("assets/assets/pbr/exports"));
    }

    let mut cmd = Command::new("python");
    cmd.arg(root.join("tools/package_release.py"));
    for pack in &packs {
        cmd.arg("--pack").arg(pack);
    }
    cmd.arg("--output").arg(&output);
    let status = cmd
        .current_dir(&root)
        .status()
        .map_err(|e| format!("无法启动打包脚本 tools/package_release.py: {e}"))?;
    if !status.success() {
        return Err("产品发行包总装失败".into());
    }
    println!("PRODUCT ASSEMBLED -> {}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_stamps_parts_runs_inspect_diff_and_passes_assembly_gate() {
        let dir = std::env::temp_dir().join(format!("mc-factory-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. 首次冲压全套标准件（revision = 1）
        cmd_stamp(&["all".into()], &dir).unwrap();
        assert!(dir.join("foundation.part").is_file());
        assert!(dir.join("dynamic.part").is_file());
        assert_eq!(
            FoundationPart::load(&dir.join("foundation.part"))
                .unwrap()
                .revision,
            1
        );

        // 2. 在工位中修改雨影系数做差值探针（不落盘时基线仍为 rev 1）
        let report = cmd_inspect(
            &[
                "foundation".into(),
                "--resolution".into(),
                "17".into(),
                "--diff".into(),
                "--set".into(),
                "rain_shadow_loss=0.50".into(),
            ],
            &dir,
        )
        .unwrap();
        assert!(report.contains("DELTA ACTIVE - BASELINE"));
        assert!(report.contains("contract: PASS"));

        // 3. 冲压新修订版自然基底部件（revision 自动递增为 2）并通过总装契约门禁
        cmd_stamp(
            &[
                "foundation".into(),
                "--set".into(),
                "rain_shadow_loss=0.32".into(),
            ],
            &dir,
        )
        .unwrap();
        let reloaded = FoundationPart::load(&dir.join("foundation.part")).unwrap();
        assert_eq!(reloaded.revision, 2);
        assert_eq!(reloaded.params.rain_shadow_loss, 0.32);

        let gate = cmd_check(&dir).unwrap();
        assert!(gate.contains("FACTORY ASSEMBLY GATE: PASS"));
        assert!(gate.contains("rev=2"));

        // 4. 离屏捕获一张仪表盘 PNG
        let png = dir.join("dashboard.png");
        cmd_capture(
            &[
                "dynamic".into(),
                "--channel".into(),
                "low_stratus".into(),
                "--resolution".into(),
                "32".into(),
                "--output".into(),
                png.to_string_lossy().into_owned(),
            ],
            &dir,
        )
        .unwrap();
        assert!(png.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
