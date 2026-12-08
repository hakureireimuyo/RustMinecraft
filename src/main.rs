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
mod camera;
mod gpu;
mod input;
mod metrics;
mod player;
mod preview;
mod render;
mod settings;
mod texture;
mod world;

use world::terrain::MapKind;

const USAGE: &str = "用法: minecraft [--map natural|generation-lod|occlusion-test] [--metrics]\n  natural         自然地形\n  generation-lod  远景用 8/4/2 列宽的网格保留山体和空岛，近景恢复完整细节\n  occlusion-test  遮挡测试场：带窗石墙、露顶塔列和开阔通道\n  --metrics       启用性能日志：每秒一行写入 metrics/run-<时间戳>.csv\nEsc 打开设置，点击选项即时应用，Esc 返回游戏。设置保存在启动目录的 settings.json。\n启动时显式地图参数和 MC_* 环境变量优先于保存值。F3 显示硬件型号与性能统计。\n日志用 MC_STAGE=<标签> 标记本次运行，MC_METRICS_DIR=<目录> 改变输出位置。\n日志末尾的 gpu_*_ms 列是各 pass 的 GPU 耗时（时间戳查询），驱动不支持时写 -1。";

const PREVIEW_HELP: &str = "  --preview       固定范围，无玩家；渲染 LOD 随观察距离变化。\n  --preview-size small|medium|large  边长 256/1024/2048 方块，默认 medium\n  --generation-step 1|2|4|8  全图生成采样步长，默认 4；1 保留洞穴与树木\n  左键抓取鼠标，Esc 释放；WASD 移动、Space/左 Shift 升降、左 Ctrl 加速、Home 恢复全景、F3 隐藏提示。";

/// 启动参数。`--help` 单独处理。
#[derive(Default, Debug, PartialEq, Eq)]
struct Startup {
    preview: Option<preview::Preview>,
    map: Option<MapKind>,
    /// 是否写每秒一行的性能日志（默认关闭，需显式 `--metrics`）
    metrics: bool,
}

fn parse_args(args: &[std::ffi::OsString]) -> Result<Option<Startup>, String> {
    let mut startup = Startup::default();
    let mut profile = preview::Preview::default();
    let mut preview_requested = false;
    let mut preview_options = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some("--metrics") => startup.metrics = true,
            Some("--preview") => preview_requested = true,
            Some("--seed") => {
                preview_options = true;
                profile.seed = Some(iter.next().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok())
                    .ok_or("--seed 需要 0 到 4294967295 的整数")?);
            }
            Some("--preview-size") => {
                preview_options = true;
                profile.size = match iter.next().and_then(|s| s.to_str()) {
                    Some("small") => preview::Size::Small,
                    Some("medium") => preview::Size::Medium,
                    Some("large") => preview::Size::Large,
                    _ => return Err("--preview-size 需要 small、medium 或 large".into()),
                };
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
                startup.map = Some(match value.to_str() {
                    Some("natural") => MapKind::Natural,
                    Some("generation-lod") => MapKind::GenerationLod,
                    Some("occlusion-test") => MapKind::OcclusionTest,
                    _ => return Err(format!("未知地图: {value:?}")),
                });
            }
            _ => return Err(format!("未知参数: {arg:?}")),
        }
    }
    if preview_requested { startup.preview = Some(profile); }
    else if preview_options { return Err("预览参数需要 --preview".into()); }
    Ok(Some(startup))
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let startup = match parse_args(&args) {
        Ok(Some(startup)) => startup,
        Ok(None) => {
            println!("{USAGE}\n{PREVIEW_HELP}\n{SEED_HELP}");
            return;
        }
        Err(e) => {
            eprintln!("{e}\n{USAGE}\n{PREVIEW_HELP}\n{SEED_HELP}");
            std::process::exit(2);
        }
    };

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new(startup.map, startup.metrics, startup.preview))
        .expect("事件循环异常退出");
}

const SEED_HELP: &str = "  --seed <整数>   复现预览种子；省略则随机。预览中按 R 换一个随机种子，F3 面板显示当前种子。";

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
        let p = parse(&["--preview-size", "large", "--preview", "--generation-step", "8"]).unwrap().unwrap().preview.unwrap();
        assert_eq!((p.size.blocks(), p.generation as usize), (2048, 8));
        assert!(parse(&["--preview-size", "large"]).is_err());
        assert!(parse(&["--preview", "--generation-step", "3"]).is_err());
        assert_eq!(startup.map, Some(MapKind::OcclusionTest));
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
        assert_eq!((startup.map, startup.metrics), (Some(MapKind::OcclusionTest), true));
    }

    #[test]
    fn every_preview_size_accepts_every_generation_step() {
        for (name, width) in [("small", 256), ("medium", 1024), ("large", 2048)] {
            for step in [1, 2, 4, 8] {
                let startup = parse(&["--preview-size", name, "--generation-step", &step.to_string(), "--preview"]).unwrap().unwrap();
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
        assert_eq!(parse(&["--help"]).unwrap(), None);
        assert!(parse(&["--map"]).is_err());
        assert!(parse(&["--map", "moon"]).is_err());
        assert!(parse(&["--metrics=1"]).is_err());
    }
}
