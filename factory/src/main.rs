fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = mc_factory::pipeline::run(&args) {
        eprintln!("mc-factory error: {err}");
        std::process::exit(1);
    }
}
