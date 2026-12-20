fn main() {
    // Vulkan loader 在部分 Windows 驱动上会输出无关的层清单告警；默认只保留错误。
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_hal=error,wgpu_core=warn"),
    )
    .init();
    let args = match std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(args) => args,
        Err(_) => {
            eprintln!("错误: 命令行参数不是有效的 UTF-8；请使用 ASCII 路径和参数");
            std::process::exit(2);
        }
    };
    if let Err(error) = space_lab::run(args) {
        eprintln!("错误: {error}");
        std::process::exit(2);
    }
}
