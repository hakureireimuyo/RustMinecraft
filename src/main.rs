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
mod render;
mod settings;
mod texture;
mod world;

use world::terrain::MapKind;

const USAGE: &str = "用法: minecraft [--map natural|generation-lod|occlusion-test] [--metrics]\n  natural         自然地形\n  generation-lod  远景用 8/4/2 列宽的网格保留山体和空岛，近景恢复完整细节\n  occlusion-test  遮挡测试场：带窗石墙、露顶塔列和开阔通道\n  --metrics       启用性能日志：每秒一行写入 metrics/run-<时间戳>.csv\nEsc 打开设置，点击选项即时应用，Esc 返回游戏。设置保存在启动目录的 settings.json。\n启动时显式地图参数和 MC_* 环境变量优先于保存值。F3 显示硬件型号与性能统计。\n日志用 MC_STAGE=<标签> 标记本次运行，MC_METRICS_DIR=<目录> 改变输出位置。\n日志末尾的 gpu_*_ms 列是各 pass 的 GPU 耗时（时间戳查询），驱动不支持时写 -1。";

/// 启动参数。`--help` 单独处理，其余解析成这两种开关。
#[derive(Default, Debug, PartialEq, Eq)]
struct Startup {
    map: Option<MapKind>,
    /// 是否写每秒一行的性能日志（默认关闭，需显式 `--metrics`）
    metrics: bool,
}

fn parse_args(args: &[std::ffi::OsString]) -> Result<Option<Startup>, String> {
    let mut startup = Startup::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some("--metrics") => startup.metrics = true,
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
    Ok(Some(startup))
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let startup = match parse_args(&args) {
        Ok(Some(startup)) => startup,
        Ok(None) => {
            println!("{USAGE}");
            return;
        }
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            std::process::exit(2);
        }
    };

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new(startup.map, startup.metrics))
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
    fn help_and_bad_arguments_are_reported() {
        assert_eq!(parse(&["--help"]).unwrap(), None);
        assert!(parse(&["--map"]).is_err());
        assert!(parse(&["--map", "moon"]).is_err());
        assert!(parse(&["--metrics=1"]).is_err());
    }
}
