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
mod player;
mod render;
mod texture;
mod world;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // 事件循环必须在主线程创建，且整个程序生命周期内只有一个。
    let event_loop = winit::event_loop::EventLoop::new().expect("创建事件循环失败");

    // run_app 会阻塞到 event_loop.exit() 被调用（点关窗按钮时）。
    // 注意它返回的 Result：事件循环走到非正常退出时才会有 Err。
    event_loop
        .run_app(&mut app::App::new())
        .expect("事件循环异常退出");
}
