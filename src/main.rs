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

const USAGE: &str = "用法: minecraft [--map natural|generation-lod|occlusion-test]\n  natural         自然地形\n  generation-lod  远景用 8/4/2 列宽的网格保留山体和空岛，近景恢复完整细节\n  occlusion-test  遮挡测试场：带窗石墙、露顶塔列和开阔通道\nEsc 打开设置，点击选项即时应用，Esc 返回游戏。设置保存在启动目录的 settings.json。\n启动时显式地图参数和 MC_* 环境变量优先于保存值。F3 显示硬件型号与性能统计。\n性能日志：每秒一行写入 metrics/run-<时间戳>.csv；MC_STAGE=<标签> 标记本次运行，MC_NO_METRICS=1 关闭。\n日志末尾的 gpu_*_ms 列是各 pass 的 GPU 耗时（时间戳查询），驱动不支持时写 -1。";

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let kind = match args.as_slice() {
        [] => None,
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            return;
        }
        [flag, value] if flag == "--map" && value == "natural" => Some(MapKind::Natural),
        [flag, value] if flag == "--map" && value == "generation-lod" => Some(MapKind::GenerationLod),
        [flag, value] if flag == "--map" && value == "occlusion-test" => Some(MapKind::OcclusionTest),
        _ => {
            eprintln!("无效的启动参数: {args:?}\n{USAGE}");
            std::process::exit(2);
        }
    };

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new(kind))
        .expect("事件循环异常退出");
}
