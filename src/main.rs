//! 程序入口。
//!
//! 这里只做三件事，保持入口文件「薄」：
//!   1. 解析命令行并初始化控制台与可选运行日志
//!   2. 通过 [`cli`] 执行不需要窗口的命令
//!   3. 把启动意图交给 winit 事件循环里的 `App`
//!
//! 所有实际逻辑都在下面声明的模块里。

// 正式发行版在 Windows 下使用 GUI 子系统启动，不弹出附带的黑框控制台终端。
#![cfg_attr(feature = "dist", windows_subsystem = "windows")]
// 骨架阶段：模块还没被引用，先允许 dead_code；功能填满后删掉这行。
#![allow(dead_code)]

mod app;
mod assets;
mod camera;
mod capture;
mod cli;
mod command;
mod config;
mod creative;
mod gpu;
mod input;
mod launch;
mod lod;
mod metrics;
mod paths;
mod player;
mod render;
mod render_mode;
mod runtime_log;
mod settings;
mod texture;
mod ui;
mod units;
mod vertex;
mod world;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let request = match cli::parse(&args) {
        Ok(request) => request,
        Err(err) => {
            eprintln!("{err}\n\n{}", cli::overview());
            std::process::exit(2);
        }
    };

    let runtime = runtime_log::init(request.runtime_log());

    // 世界文件、列表和 Rerun 导出都不需要窗口：执行完直接退出。
    let (launch, materials) = match cli::start(request) {
        Ok(Some(prepared)) => prepared,
        Ok(None) => {
            drop(runtime);
            runtime_log::shutdown();
            return;
        }
        Err(err) => {
            log::error!(target: "runtime", "launch_failed {err}");
            if args.is_empty() {
                paths::record_fatal_error("launch_failed", &err);
            }
            if !paths::IS_DIST || !args.is_empty() {
                eprintln!("错误: {err}");
            }
            drop(runtime);
            runtime_log::shutdown();
            std::process::exit(2);
        }
    };

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    let result = event_loop.run_app(&mut app::App::with_materials(launch, materials));
    drop(runtime);
    runtime_log::shutdown();
    result.expect("事件循环异常退出");
}
