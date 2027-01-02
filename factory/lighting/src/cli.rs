use crate::{
    frame,
    rays::{self, Mode},
    scene::CASES,
};

const HELP: &str = "\
lighting: 三维光照渲染与独立射线诊断

用法:
  lighting check              核对工厂光照核心的三维帧和逐射线结果
  lighting view --scene atrium
  lighting view --scene atrium --look reference
  lighting capture --scene atrium --look lightmap --channel sky-level
  lighting capture --scene walls --look display
  lighting capture --scene cave --channel local
  lighting capture --scene atrium --channel voxel-reads
  lighting inspect mountain    固定远山、低太阳，核对接缝、换档和转身的地面阴影
  lighting capture mountain [--output 路径]
  lighting inspect mountain --compare proxy
  lighting capture mountain --compare proxy [--output 路径]
  lighting inspect --scene walls --width 1920 --height 1080
  lighting inspect --scene walls --without local-filter
  lighting inspect --scene atrium --precheck audit
  lighting inspect --scene atrium --path-tiles all
  lighting inspect --scene atrium --compare words
  lighting bench --scene walls --visibility-cache on --samples 30
  lighting bench --scene walls --compare words --samples 30
  lighting capture --scene cave --local-layout cube --word-cache on
  lighting bench --scene atrium --refresh every --samples 15
  lighting bench --scene atrium --without local-occlusion
  lighting inspect --case walls --ray 0
  lighting bench --case sun-up --samples 15

光照工位（独立三维渲染，只有 view 需要桌面）:
  --scene <名称>          三维场景（默认 atrium）
  --width / --height      单边 16..4096 像素，默认 640x360
  --time <秒>             当天时刻 0..86400，默认按场景设置
  --look <名称>           view / capture 对照 Mellow 3.5.1 与独立光影包
                          1 native 原版（默认），2 lightmap 只换受光，3 display 只换显示，4 reference 两者合用，5 mellow 独立第二光影
                          光照图只接受 --without local、shadow、post，使用顶点光级和静态阴影
  --channel <名称>        view / capture 的分量或热力图（热力图仅统计最近不透明面）
  --output <路径>         capture 的输出 PNG 路径
  --local-layout <布局>   linear、brick、morton（竖列八格）或 cube（2×2×2），默认 linear
  --sun-layout <布局>     linear、brick、morton，默认 linear
  --word-cache off|on     局部光在一条射线内复用上一个掩码字，默认 off，不跳格
  --visibility-cache off|on  按灯缓存静态遮挡，默认 off；不与其他遮挡诊断或四组对照混用
  --compare words         inspect 核对四组计数和像素，bench 轮换计时；不与局部光选项混用
                          A/B=linear、C/D=cube；A/C 逐格读字，B/D 复用
  --compare proxy         mountain 专用，比较独立投影、山洞与自然地形分块，报告建网耗时和上传量
  --precheck audit        仅 inspect 三维完整局部光：逐射线核对三维占用预判，不跳过原 DDA
  --path-tiles 2|4|8|all  仅 inspect 三维完整局部光：沿真实 DDA 统计空区潜力，与 --precheck 互斥
  --without <环节>        局部光三选一: local-filter（去玻璃过滤）、local-occlusion（去全部遮挡）、local（去局部受光）
                          可另加 --without shadow、sun-filter 或 post（inspect 无 post）
  --refresh cached|every  bench 静态阴影预热后复用（默认）或每帧重绘
  窗口: 1–5 切换对照，Tab 换场景，方括号换通道，左右改时刻，L/S/O 切换局部光、阴影和后处理，P 打印重放命令
        原版受光可用 V 轮换四种局部光模式，G 切换日光玻璃过滤
  --case <名称|all>       inspect / bench 改跑独立射线诊断，不与三维参数混用
  --ray <编号>            inspect 指定单个 --case 中的一条射线，输出逐格地址
  --samples <次数>        bench 每轮计时次数，1..100（默认 15，三轮，--compare words 四轮；需要时间戳）
";

pub fn run(args: &[String]) -> Result<(), String> {
    let mut args = args.iter();
    let cmd = args.next().map(String::as_str).unwrap_or("help");
    let opts = args.as_slice();
    if opts.first().is_some_and(|s| s == "lighting") {
        return Err(format!("请去掉工位名，使用 `lighting {cmd}` 后直接跟选项"));
    }
    if let [name, rest @ ..] = opts
        && name == "mountain"
        && matches!(cmd, "inspect" | "capture")
    {
        return frame::mountain::command(cmd, rest);
    }
    let ray_case = opts.iter().step_by(2).any(|s| s == "--case");
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            println!("  --scene: {}", frame::SCENES.join(", "));
            println!(
                "  native / display --channel: {}",
                frame::CHANNELS.join(", ")
            );
            println!(
                "  lightmap / reference --channel: {}",
                frame::LIGHTMAP_CHANNELS.join(", ")
            );
            println!("  --case: {}", CASES.join(", "));
        }
        "check" if opts.is_empty() => {
            print!("{}", rays::run(Mode::Check, opts)?);
            frame::check()?;
        }
        "check" => return Err("固定对照不接受参数，请运行 `lighting check`".into()),
        "view" => frame::view(opts)?,
        "capture" => frame::capture(opts)?,
        "inspect" if ray_case => print!("{}", rays::run(Mode::Inspect, opts)?),
        "inspect" => print!("{}", frame::inspect(opts)?),
        "bench" if ray_case => print!("{}", rays::run(Mode::Bench, opts)?),
        "bench" => frame::bench(opts)?,
        other => {
            return Err(format!("未知命令 `{other}`；运行 `lighting help` 查看用法"));
        }
    }
    Ok(())
}
