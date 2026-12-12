//! 程序入口。
//!
//! 这里只做三件事，保持入口文件「薄」：
//!   1. 初始化日志（`RUST_LOG=debug` 可提高级别）
//!   2. 解析命令行（[`cli`]），执行不需要窗口的命令
//!   3. 把启动意图交给 winit 事件循环里的 `App`
//!
//! 所有实际逻辑都在下面声明的模块里。

// 骨架阶段：模块还没被引用，先允许 dead_code；功能填满后删掉这行。
#![allow(dead_code)]

mod app;
mod assets;
mod camera;
mod capture;
mod cli;
mod command;
mod config;
mod gpu;
mod input;
mod launch;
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

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let request = match cli::parse(&args) {
        Ok(request) => request,
        Err(err) => {
            eprintln!("{err}\n\n{}", cli::overview());
            std::process::exit(2);
        }
    };

    // 世界文件、列表和 Rerun 导出都不需要窗口：执行完直接退出。
    let launch = match cli::run(request) {
        Ok(Some(launch)) => launch,
        Ok(None) => return,
        Err(err) => {
            eprintln!("错误: {err}");
            std::process::exit(2);
        }
    };

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new(launch))
        .expect("事件循环异常退出");
}