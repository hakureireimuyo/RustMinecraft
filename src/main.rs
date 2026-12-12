//! 程序入口。
//!
//! 这里只做三件事，保持入口文件「薄」：
//!   1. 初始化日志（`RUST_LOG=debug` 可提高级别）
//!   2. 构造 `App`
//!   3. 把 `App` 交给 winit 的事件循环
//!
//! 所有实际逻辑都在下面声明的模块里。

// 骨架阶段：模块还没被引用，先允许 dead_code；功能填满后删掉这行。
#![allow(dead_code)]

mod app;
mod assets;
mod camera;
mod config;
mod gpu;
mod input;
mod lod;
mod metrics;
mod player;
mod preview;
mod render;
mod render_mode;
mod settings;
mod texture;
mod ui;
mod units;
mod vertex;
mod world;

use world::MapKind;

use std::path::PathBuf;

const HELP: &str = "用法：
  minecraft help | --help | -h        显示详细帮助并退出，不打开窗口
  minecraft [--map <地图>] [--metrics]
  minecraft --preview [--size <倍数>x] [--map <地图>] [--generation-step <步长>] [--seed <整数>] [--metrics]

地图与游戏：
  <场景名>         从 assets/scenes/<场景名>.json 读取，例如 grass-parallax
  P 切换视差，O 切换 PBR 表面光照；游戏和预览都生效。
  natural          自然地形
  generation-lod   远景以稀疏列生成地表和空岛，近景恢复完整细节
  occlusion-test   固定遮挡测试场：带窗石墙、露顶塔列和开阔通道
  Esc 打开设置或返回游戏，F3 显示调试面板。设置保存在启动目录的 settings.json。

地形预览（无玩家，固定边界，渲染 LOD 随观察距离变化）：
  --size <倍数>x                      边长按正整数倍放大，默认 1x（256 方块）；10x 为 2560 方块
  --generation-step 1|2|4|8           全图采样步长，默认 4；1 保留洞穴和树木
  --seed <0..4294967295>              复现指定种子，省略则随机
  --rerun                             生成后启动 Rerun Viewer（需 --features rerun 构建，并已安装 rerun 命令）
  --rerun-save <文件>                 生成后写入 .rrd，稍后用 rerun <文件> 打开
  --rerun-step <1..16>                导出网格的采样步长；不小于 --generation-step，自动取 2 的幂
  左键抓取鼠标，Esc 释放；WASD 或方向键移动，Space/左 Shift 升降。
  持续移动 3 秒从游戏基础飞行速度加速到 10 倍；松开停下，再次移动从 1 倍起步。
  R 换随机种子，Home 回到低空起点，F3 显示或隐藏当前种子和操作提示。

性能日志：
  F6               在游戏或预览窗口切换最近 120 秒的 FPS、GPU 毫秒、区块数、地形内存曲线。
  --metrics        启动时显示曲线，并每秒写入一行到 metrics/run-<时间戳>.csv。GPU 计时不可用时写 -1。
  MC_STAGE 设置运行标签，MC_METRICS_DIR 更改输出目录。

示例：
  minecraft --preview --size 10x --seed 42 --generation-step 4
  minecraft --map occlusion-test --metrics
  cargo run --release --features rerun -- --preview --size 4x --seed 42 --rerun";

/// 启动参数。`--help` 单独处理。
#[derive(Default, Debug, PartialEq)]
struct Startup {
    preview: Option<preview::Preview>,
    map: Option<MapKind>,
    /// 是否写每秒一行的性能日志（默认关闭，需显式 `--metrics`）
    metrics: bool,
    /// 导出到 Rerun 的方式；`None` 表示不导出。需要 `--features rerun` 构建。
    rerun: Option<RerunOutput>,
    /// Rerun 网格采样步长；默认跟随 `--generation-step`。
    rerun_step: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RerunOutput {
    /// 启动 Rerun Viewer 并推送。
    Spawn,
    /// 只写 `.rrd` 文件。
    Save(PathBuf),
}

fn parse_args(args: &[std::ffi::OsString]) -> Result<Option<Startup>, String> {
    let mut startup = Startup::default();
    let mut profile = preview::Preview::default();
    let mut preview_requested = false;
    let mut preview_options = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("help" | "--help" | "-h") => return Ok(None),
            Some("--metrics") => startup.metrics = true,
            Some("--preview") => preview_requested = true,
            Some("--seed") => {
                preview_options = true;
                profile.seed = Some(iter.next().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok())
                    .ok_or("--seed 需要 0 到 4294967295 的整数")?);
            }
            Some("--size") => {
                preview_options = true;
                let expr = iter.next().and_then(|s| s.to_str()).ok_or("缺少预览尺寸，例如 --size 10x")?;
                profile.size = preview::Size::parse(expr)?;
            }
            Some("--generation-step") => {
                use world::surface::ColumnStep::*;
                preview_options = true;
                profile.generation = match iter.next().and_then(|s| s.to_str()) {
                    Some("1") => Exact, Some("2") => Two, Some("4") => Four, Some("8") => Eight,
                    _ => return Err("--generation-step 需要 1、2、4 或 8".into()),
                };
            }
            Some("--map") => {
                let value = iter.next().ok_or("--map 需要一个值")?;
                startup.map = Some(MapKind::named(value.to_str().ok_or("地图名称不是 UTF-8")?)?);
            }
            Some("--rerun") => {
                preview_options = true;
                if startup.rerun.is_some() {
                    return Err("--rerun 与 --rerun-save 只能二选一".into());
                }
                startup.rerun = Some(RerunOutput::Spawn);
            }
            Some("--rerun-save") => {
                preview_options = true;
                let path = iter
                    .next()
                    .ok_or("--rerun-save 需要输出文件名，例如 --rerun-save terrain.rrd")?;
                if startup.rerun.is_some() {
                    return Err("--rerun 与 --rerun-save 只能二选一".into());
                }
                startup.rerun = Some(RerunOutput::Save(PathBuf::from(path)));
            }
            Some("--rerun-step") => {
                preview_options = true;
                startup.rerun_step = Some(
                    iter.next()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|n| (1..=16).contains(n))
                        .ok_or("--rerun-step 需要 1 到 16 的整数")?,
                );
            }
            _ => return Err(format!("未知参数: {arg:?}")),
        }
    }
    if preview_requested { startup.preview = Some(profile); }
    else if preview_options { return Err("预览参数需要 --preview".into()); }
    Ok(Some(startup))
}

#[cfg(feature = "rerun")]
fn export_rerun(startup: &Startup, output: RerunOutput) {
    let mut profile = startup.preview.expect("--rerun 需要 --preview");
    let kind = startup.map.clone().unwrap_or(MapKind::Natural);
    let seed = profile
        .seed
        .unwrap_or_else(|| getrandom::u32().expect("无法获取随机地图种子"));
    profile.seed = Some(seed);

    let started = std::time::Instant::now();
    let world = world::World::preview(seed, kind, profile);
    let generation_ms = started.elapsed().as_secs_f64() * 1000.0;

    let viz_output = match output {
        RerunOutput::Spawn => world::viz::VizOutput::Spawn,
        RerunOutput::Save(path) => world::viz::VizOutput::Save(path),
    };
    if let Err(err) = world::viz::log_preview(
        &world,
        seed,
        profile,
        viz_output,
        startup.rerun_step,
        generation_ms,
    ) {
        eprintln!("Rerun 导出失败: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(feature = "rerun"))]
fn export_rerun(_startup: &Startup, _output: RerunOutput) {
    eprintln!(
        "当前构建没有启用 Rerun。请改用：\n  cargo run --release --features rerun -- --preview --rerun"
    );
    std::process::exit(2);
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // 环境变量只在这里进入程序：地形噪声的 persistence 必须在生成前固定下来。
    world::terrain::set_persistence(config::persistence());

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let startup = match parse_args(&args) {
        Ok(Some(startup)) => startup,
        Ok(None) => {
            println!("{HELP}");
            return;
        }
        Err(e) => {
            eprintln!("{e}\n{HELP}");
            std::process::exit(2);
        }
    };

    // Rerun 导出是纯 CPU、无窗口的离线流程：生成完直接退出，不进入事件循环。
    if let Some(output) = startup.rerun.clone() {
        export_rerun(&startup, output);
        return;
    }

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new(startup.map, startup.metrics, startup.preview))
        .expect("事件循环异常退出");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Startup>, String> {
        let args: Vec<_> = args.iter().map(std::ffi::OsString::from).collect();
        parse_args(&args)
    }

    #[test]
    fn preview_is_opt_in_and_composes_with_map() {
        assert!(parse(&[]).unwrap().unwrap().preview.is_none());
        let startup = parse(&["--map", "occlusion-test", "--preview"]).unwrap().unwrap();
        assert_eq!(startup.preview, Some(preview::Preview::default()));
        assert_eq!(startup.preview.unwrap().size.blocks(), 256);
        assert!(parse(&["--preview", "--generation-step", "3"]).is_err());
        assert_eq!(startup.map, Some(MapKind::named("occlusion-test").unwrap()));
    }

    #[test]
    fn metrics_is_off_unless_requested_and_composes_with_map() {
        assert_eq!(parse(&[]).unwrap(), Some(Startup::default()));
        assert!(!parse(&[]).unwrap().unwrap().metrics);
        let startup = parse(&["--metrics"]).unwrap().unwrap();
        assert!(startup.metrics && startup.map.is_none());
        let startup = parse(&["--map", "generation-lod", "--metrics"]).unwrap().unwrap();
        assert_eq!((startup.map, startup.metrics), (Some(MapKind::GenerationLod), true));
        let startup = parse(&["--metrics", "--map", "occlusion-test"]).unwrap().unwrap();
        assert_eq!((startup.map, startup.metrics), (Some(MapKind::named("occlusion-test").unwrap()), true));
    }

    #[test]
    fn size_flag_accepts_positive_edge_multipliers_in_preview() {
        let p = parse(&["--preview", "--size", "10x"]).unwrap().unwrap().preview.unwrap();
        assert_eq!(p.size.blocks(), 2560);
        assert!(parse(&["--size", "10x"]).is_err());
        assert!(parse(&["--preview", "--size"]).is_err());
        assert!(parse(&["--preview", "size*10"]).is_err());
        assert!(parse(&["--preview", "--preview-size", "10x"]).is_err());
        for invalid in ["0x", "10", "1.5x", "4294967295x", "size*10"] {
            assert!(parse(&["--preview", "--size", invalid]).is_err());
        }
    }

    #[test]
    fn every_preview_size_accepts_every_generation_step() {
        for (expr, width) in [("1x", 256), ("3x", 768), ("10x", 2560)] {
            for step in [1, 2, 4, 8] {
                let startup = parse(&["--size", expr, "--generation-step", &step.to_string(), "--preview"]).unwrap().unwrap();
                let profile = startup.preview.unwrap();
                assert_eq!((profile.size.blocks(), profile.generation as i32), (width, step));
            }
        }
    }

    #[test]
    fn preview_seed_is_optional_and_checked() {
        assert_eq!(parse(&["--preview"]).unwrap().unwrap().preview.unwrap().seed, None);
        for seed in [0, 42, u32::MAX] {
            assert_eq!(parse(&["--seed", &seed.to_string(), "--preview"]).unwrap().unwrap().preview.unwrap().seed, Some(seed));
        }
        for args in [&["--preview", "--seed"][..], &["--preview", "--seed", "4294967296"], &["--seed", "0"]] {
            assert!(parse(args).is_err());
        }
    }

    #[test]
    fn help_and_bad_arguments_are_reported() {
        for alias in ["help", "--help", "-h"] {
            assert_eq!(parse(&[alias]).unwrap(), None);
        }
        assert!(parse(&["--map"]).is_err());
        assert!(parse(&["--map", "moon"]).is_err());
        assert!(parse(&["--metrics=1"]).is_err());
    }
}
