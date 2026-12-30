mod cli;
mod core;
mod frame;
mod gpu;
mod layout;
mod rays;
mod scene;
mod shader;
mod trace;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = cli::run(&args) {
        eprintln!("{} error: {err}", env!("CARGO_PKG_NAME"));
        std::process::exit(1);
    }
}
