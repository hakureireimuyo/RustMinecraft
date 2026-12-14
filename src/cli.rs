//! 命令行：把参数解析成明确的命令；不需要窗口的部分（世界文件、列表、导出）也在这里执行。
//!
//! 结构固定为「命令 + 世界名 + 选项」：命令决定做什么（新建 / 修改 / 游戏 / 预览 / 导出），
//! 世界名决定用哪份配置，选项只覆盖这次运行。这样每个行为都能在命令行上说清楚，
//! 而不是靠几个散落的开关互相推断。

use std::ffi::OsString;
use std::path::PathBuf;

use crate::launch::{Capture, CameraSpec, Launch, Mode as LaunchMode};
use crate::preview::Size;
use crate::world::{Algorithm, ChunkStore, MapKind};
use crate::world::spec::{Mode as WorldMode, WorldSpec};
use crate::world::surface::ColumnStep;

const USAGE: &str = "\
用法：
  minecraft help [<命令>]                    显示帮助；给出命令名时只看该命令
  minecraft new <名字> [选项]                创建世界并写入 worlds/<名字>.world
  minecraft set <名字> [选项]                修改已有世界的参数
  minecraft show <名字>                      查看世界存档（二进制）和地形缓存状态
  minecraft list                             列出 worlds/ 里的世界
  minecraft maps                             列出生成算法和可加载的固定地图
  minecraft delete <名字>                    删除世界文件
  minecraft play [<名字>] [选项]             以游戏模式打开；省略名字表示临时世界
  minecraft preview [<名字>] [选项]          以预览模式打开；省略名字表示临时世界
  minecraft open <名字>                      按世界保存的默认模式打开
  minecraft bake <名字> [选项]               预生成地形写入 worlds/<名字>/（近处精确、远处 LOD）
  minecraft capture [<名字>] [选项]          无窗口渲染一帧并写成 PNG
  minecraft export rerun [<名字>] [选项]     把地形导出到 Rerun，不打开窗口

世界参数（play / preview / open / export / new / set 通用）：
  --seed <整数|random>        世界种子 0..4294967295；random = 每次启动随机（默认）
  --algorithm <算法>          世界生成算法：natural（默认）、generation-lod
  --map <地图|none>           载入固定地图，优先于 --algorithm；none 清除固定地图
  --size <倍数>x              预览边长，正整数倍数，默认 1x（256 方块）
  --generation-step <1|2|4|8> 预览采样步长，默认 4；1 保留洞穴和树木
  --mode <play|preview>       世界默认打开方式，只对 new / set 生效

运行与导出：
  --metrics                   显示性能曲线，并每秒写一行到 metrics/run-<时间戳>.csv
  --force                     覆盖已有世界文件，只对 new 生效
  --output <文件>             写入文件（export 的 .rrd 或 capture 的 .png）
  --export-step <1..16>       导出网格采样步长，默认跟随 --generation-step

预生成（bake）：
  --detail <区块>             近处全细节半径（区块 ×16 方块），默认取 settings.json 的 detail
  --distance <区块>           预生成半径（区块 ×16 方块），默认取 settings.json 的 distance

截图（capture，全部无窗口）：
  --output <文件.png>         默认 captures/capture.png
  --wait <秒>                 先渲染/流式加载多久再取帧，默认 2
  --time <秒|别名>            固定太阳时刻（day/noon/sunset/night/midnight/sunrise），默认用上午光照
  --resolution <宽>x<高>      输出尺寸，默认 1280x720
  --camera <x,y,z,yaw,pitch>  观察位置与朝向，角度用度；省略则用地图/预览默认相机
  --mode <play|preview>       用流式世界还是固定边界预览，默认 play
  --no-post                   关闭 HDR 后处理，输出原始光照

play / preview / export 里给出的参数只影响这次运行；要长期保存请用 set。
";

const COMMON: &str = "\
按键：
  预览：左键抓鼠标，Esc 释放；WASD 或方向键移动，Space / 左 Shift 升降；
        持续移动 3 秒加速到 10 倍；R 换随机种子，Home 回到起点。
  游戏：左键抓鼠标；Space 跳跃或展翼，双击 Space 自由飞行；G 收/展鞘翅；
        F4 快照视角；Esc 打开设置。
  两种模式：P 切换视差，O 切换 PBR 表面光照，F3 调试面板，F6 性能曲线。

环境变量：
  MC_STAGE / MC_METRICS_DIR / MC_VIEW_RADIUS / MC_LOAD_RADIUS / MC_PERSISTENCE /
  MC_WOBBLE / MC_NO_GREEDY / MC_OCCLUSION / MC_NO_SHADOWS / MC_NO_VSYNC / MC_MODE /
  MC_RESOURCE_PACK

示例：
  minecraft new hills --seed 999 --algorithm generation-lod
  minecraft set hills --size 4x --generation-step 1
  minecraft preview hills
  minecraft play hills --metrics
  minecraft export rerun hills --output hills.rrd
";

const COMMANDS: &[&str] = &[
    "help", "new", "set", "show", "list", "maps", "delete", "play", "preview", "open", "bake",
    "capture", "export",
];

pub fn overview() -> String {
    format!("{USAGE}\n{COMMON}")
}

pub fn help(topic: Option<&str>) -> Result<String, String> {
    let Some(topic) = topic else {
        return Ok(overview());
    };
    let text = match topic {
        "help" => "用法：minecraft help [<命令>]\n\n不带参数时显示总览；给出命令名时只显示该命令。",
        "new" => "用法：minecraft new <名字> [选项]\n\n\
创建世界并写入 worlds/<名字>.world（紧凑二进制存档）。已有同名文件时报错，加 --force 覆盖。\n\
默认打开方式按固定地图的 preview 标记推断，可以用 --mode 指定。\n\n\
可用选项：世界参数、--force。",
        "set" => "用法：minecraft set <名字> [选项]\n\n\
读出已有世界、应用给出的参数后写回；没提到的字段保持不变。\n\
改变固定地图或算法时，如果没有给 --mode，会重新推断默认打开方式。\n\n\
可用选项：世界参数（含 --mode）。",
        "show" => "用法：minecraft show <名字>\n\n读出二进制存档并打印可读摘要。",
        "list" => "用法：minecraft list\n\n列出 worlds/ 里每个世界的默认模式、生成来源、种子和预览参数。",
        "maps" => "用法：minecraft maps\n\n列出可用的世界生成算法和 assets/scenes 里的固定地图。",
        "delete" => "用法：minecraft delete <名字>\n\n删除 worlds/<名字>.world。",
        "play" => "用法：minecraft play [<名字>] [选项]\n\n\
流式加载、无限世界的游戏模式。省略名字时不读世界文件，交给 settings.json 决定生成算法。\n\n\
可用选项：世界参数、--metrics。",
        "preview" => "用法：minecraft preview [<名字>] [选项]\n\n\
固定边界、无玩家的地形预览，一次生成整张地图。\n\n\
可用选项：世界参数、--metrics。",
        "open" => "用法：minecraft open <名字> [选项]\n\n\
读世界文件，按里面保存的 mode 选择游戏或预览。\n\n\
可用选项：世界参数、--metrics。",
        "bake" => "用法：minecraft bake <名字> [--detail <区块>] [--distance <区块>]\n\n\
按游戏内流式加载的精度分层预生成地形：近处是完整区块的精确列数据，远处按世界算法的精度，\n\
写进 worlds/<名字>/seed-<种子>/regions/。完成后再 play 直接读缓存，不再重新计算地形。\n\
第一次 bake 会把随机种子固定写回世界文件；缓存按种子分目录，临时换种子不会破坏原缓存。\n\n\
可用选项：世界参数、--detail、--distance。",
        "export" => "用法：minecraft export rerun [<名字>] [选项]\n\n\
无窗口地生成整张预览地图并导出到 Rerun，需要 --features rerun 构建。\n\
省略 --output 时启动 Viewer；给出 --output 时只写 .rrd。\n\n\
可用选项：世界参数、--output、--export-step。",
        "capture" => "用法：minecraft capture [<名字>] [选项]\n\n\
无窗口渲染一帧并写成 PNG：不创建窗口、不显示画面，直接读回离屏纹理。\n\
默认用游戏模式生成并流式加载；--mode preview 则用固定边界预览。\n\
--camera 的位置单位是方块，yaw/pitch 用度；省略时使用地图或预览的默认相机。\n\n\
可用选项：世界参数（含 --mode）、--output、--wait、--time、--resolution、--camera、--no-post。",
        _ => return Err(format!("未知命令: {topic}\n\n运行 minecraft help 查看全部命令")),
    };
    Ok(format!("{text}\n\n{COMMON}"))
}

#[derive(Debug, PartialEq)]
pub enum Request {
    Help(Option<String>),
    List,
    Maps,
    Show(String),
    Delete(String),
    New(Edit),
    Set(Edit),
    Play {
        open: Open,
        metrics: bool,
    },
    Preview {
        open: Open,
        metrics: bool,
    },
    Open {
        open: Open,
        metrics: bool,
    },
    Bake {
        open: Open,
        detail: Option<i32>,
        distance: Option<i32>,
    },
    Capture {
        open: Open,
        output: PathBuf,
        wait: f32,
        time: Option<f32>,
        resolution: (u32, u32),
        camera: Option<CameraSpec>,
        post: bool,
    },
    Export {
        open: Open,
        output: Option<PathBuf>,
        step: Option<usize>,
    },
}

/// 用哪份配置 + 这次运行的覆盖。
#[derive(Debug, Default, PartialEq)]
pub struct Open {
    pub world: Option<String>,
    pub overrides: Overrides,
}

impl Open {
    /// 是否明确指定了生成来源。没有指定时不写死算法，让 settings.json 决定。
    fn selects_map(&self) -> bool {
        self.world.is_some() || self.overrides.changes_map()
    }
}

#[derive(Debug, PartialEq)]
pub struct Edit {
    pub name: String,
    pub overrides: Overrides,
    pub force: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Overrides {
    pub seed: Seed,
    pub algorithm: Option<Algorithm>,
    pub map: Map,
    pub size: Option<Size>,
    pub generation_step: Option<ColumnStep>,
    pub mode: Option<WorldMode>,
}

#[derive(Debug, Default, PartialEq)]
pub enum Seed {
    #[default]
    Unchanged,
    Random,
    Fixed(u32),
}

#[derive(Debug, Default, PartialEq)]
pub enum Map {
    #[default]
    Unchanged,
    None,
    Named(String),
}

impl Overrides {
    fn apply(&self, spec: &mut WorldSpec) {
        match self.seed {
            Seed::Unchanged => {}
            Seed::Random => spec.seed = None,
            Seed::Fixed(seed) => spec.seed = Some(seed),
        }
        // --map 优先于 --algorithm，所以先写算法再写地图。
        if let Some(algorithm) = self.algorithm {
            spec.algorithm = algorithm;
            spec.map = None;
        }
        match &self.map {
            Map::Unchanged => {}
            Map::None => spec.map = None,
            Map::Named(name) => spec.map = Some(name.clone()),
        }
        if let Some(size) = self.size {
            spec.size = size;
        }
        if let Some(step) = self.generation_step {
            spec.generation_step = step;
        }
        if let Some(mode) = self.mode {
            spec.mode = mode;
        }
    }

    fn changes_map(&self) -> bool {
        self.algorithm.is_some() || self.map != Map::Unchanged
    }
}

#[derive(Debug, Default, PartialEq)]
struct Flags {
    overrides: Overrides,
    metrics: bool,
    force: bool,
    output: Option<PathBuf>,
    export_step: Option<usize>,
    camera: Option<CameraSpec>,
    wait: Option<f32>,
    time: Option<f32>,
    detail: Option<i32>,
    distance: Option<i32>,
    resolution: Option<(u32, u32)>,
    no_post: bool,
}

pub fn parse(args: &[OsString]) -> Result<Request, String> {
    let Some(first) = args.first() else {
        return Ok(Request::Play {
            open: Open::default(),
            metrics: false,
        });
    };
    let command = first.to_str().ok_or("命令不是 UTF-8")?;
    let rest = &args[1..];
    if COMMANDS.contains(&command)
        && rest
            .iter()
            .filter_map(|arg| arg.to_str())
            .any(is_help_flag)
    {
        return Ok(Request::Help(Some(command.to_owned())));
    }
    match command {
        "help" | "--help" | "-h" => {
            if rest.len() > 1 {
                return Err("help 只接受一个命令名".into());
            }
            Ok(Request::Help(
                rest.first().and_then(|arg| arg.to_str()).map(str::to_owned),
            ))
        }
        "list" => {
            no_arguments(rest, "list")?;
            Ok(Request::List)
        }
        "maps" => {
            no_arguments(rest, "maps")?;
            Ok(Request::Maps)
        }
        "show" => Ok(Request::Show(single_name(rest, "show")?)),
        "delete" => Ok(Request::Delete(single_name(rest, "delete")?)),
        "new" => {
            let (name, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::New(Edit {
                name: required_name(name, "new")?,
                overrides: flags.overrides,
                force: flags.force,
            }))
        }
        "set" => {
            let (name, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Set(Edit {
                name: required_name(name, "set")?,
                overrides: flags.overrides,
                force: flags.force,
            }))
        }
        "play" => {
            let (world, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Play {
                open: Open {
                    world,
                    overrides: flags.overrides,
                },
                metrics: flags.metrics,
            })
        }
        "preview" => {
            let (world, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Preview {
                open: Open {
                    world,
                    overrides: flags.overrides,
                },
                metrics: flags.metrics,
            })
        }
        "open" => {
            let (world, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Open {
                open: Open {
                    world: Some(required_name(world, "open")?),
                    overrides: flags.overrides,
                },
                metrics: flags.metrics,
            })
        }
        "capture" => {
            let (world, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Capture {
                open: Open {
                    world,
                    overrides: flags.overrides,
                },
                output: flags
                    .output
                    .unwrap_or_else(|| PathBuf::from("captures/capture.png")),
                wait: flags.wait.unwrap_or(2.0),
                time: flags.time,
                resolution: flags.resolution.unwrap_or((1280, 720)),
                camera: flags.camera,
                post: !flags.no_post,
            })
        }
        "bake" => {
            let (world, flags) = parse_flags(rest)?;
            check(&flags, command)?;
            Ok(Request::Bake {
                open: Open {
                    world: Some(required_name(world, "bake")?),
                    overrides: flags.overrides,
                },
                detail: flags.detail,
                distance: flags.distance,
            })
        }
        "export" => parse_export(rest),
        _ => Err(unknown_command(command)),
    }
}

fn parse_export(rest: &[OsString]) -> Result<Request, String> {
    let Some(target) = rest.first().and_then(|arg| arg.to_str()) else {
        return Err("export 需要导出目标：minecraft export rerun [<名字>] [选项]".into());
    };
    if target != "rerun" {
        return Err(format!(
            "未知的导出目标: {target}；目前只支持 rerun\n\n运行 minecraft help export 查看用法"
        ));
    }
    let (world, flags) = parse_flags(&rest[1..])?;
    check(&flags, "export")?;
    Ok(Request::Export {
        open: Open {
            world,
            overrides: flags.overrides,
        },
        output: flags.output,
        step: flags.export_step,
    })
}

fn parse_flags(rest: &[OsString]) -> Result<(Option<String>, Flags), String> {
    let mut world = None;
    let mut flags = Flags::default();
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].to_str().ok_or("参数不是 UTF-8")?;
        if arg.starts_with('-') {
            i = parse_flag(rest, i, &mut flags)?;
        } else {
            if world.replace(arg.to_owned()).is_some() {
                return Err(format!("只接受一个世界名，多余的参数: {arg}"));
            }
            i += 1;
        }
    }
    Ok((world, flags))
}

fn parse_flag(rest: &[OsString], i: usize, flags: &mut Flags) -> Result<usize, String> {
    let arg = rest[i].to_str().unwrap_or_default();
    let value = |flag: &str| flag_value(rest, i, flag);
    let mut next = i + 1;
    match arg {
        "--metrics" => flags.metrics = true,
        "--force" => flags.force = true,
        "--seed" => {
            let seed = value(arg)?;
            flags.overrides.seed = if seed == "random" {
                Seed::Random
            } else {
                Seed::Fixed(seed.parse().map_err(|_| {
                    format!("--seed 需要 0 到 4294967295 的整数，或 random：{seed}")
                })?)
            };
            next += 1;
        }
        "--algorithm" => {
            flags.overrides.algorithm = Some(Algorithm::named(value(arg)?)?);
            next += 1;
        }
        "--map" => {
            let name = value(arg)?;
            flags.overrides.map = if name == "none" {
                Map::None
            } else {
                Map::Named(name.to_owned())
            };
            next += 1;
        }
        "--size" => {
            flags.overrides.size = Some(Size::parse(value(arg)?).map_err(str::to_owned)?);
            next += 1;
        }
        "--generation-step" => {
            let step = value(arg)?;
            flags.overrides.generation_step = Some(ColumnStep::named(step).ok_or_else(|| {
                format!("--generation-step 需要 1、2、4 或 8：{step}")
            })?);
            next += 1;
        }
        "--mode" => {
            flags.overrides.mode = Some(WorldMode::named(value(arg)?)?);
            next += 1;
        }
        "--output" => {
            flags.output = Some(PathBuf::from(value(arg)?));
            next += 1;
        }
        "--export-step" => {
            let step = value(arg)?;
            flags.export_step = Some(
                step.parse::<usize>()
                    .ok()
                    .filter(|value| (1..=16).contains(value))
                    .ok_or_else(|| format!("--export-step 需要 1 到 16 的整数：{step}"))?,
            );
            next += 1;
        }
        "--camera" => {
            flags.camera = Some(parse_camera(raw_value(rest, i, arg)?)?);
            next += 1;
        }
        "--wait" => {
            let seconds = value(arg)?;
            flags.wait = Some(
                seconds
                    .parse::<f32>()
                    .ok()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .ok_or_else(|| format!("--wait 需要非负秒数：{seconds}"))?,
            );
            next += 1;
        }
        "--time" => {
            let text = value(arg)?;
            flags.time = Some(
                crate::command::time_value(text)
                    .map_err(|error| format!("--time 参数无效：{text}（{error}）"))?,
            );
            next += 1;
        }
        "--detail" => {
            flags.detail = Some(parse_radius(value(arg)?, arg, 1, 64)?);
            next += 1;
        }
        "--distance" => {
            flags.distance = Some(parse_radius(value(arg)?, arg, 2, 256)?);
            next += 1;
        }
        "--resolution" => {
            flags.resolution = Some(parse_resolution(value(arg)?)?);
            next += 1;
        }
        "--no-post" => flags.no_post = true,
        _ => return Err(unknown_argument(arg)),
    }
    Ok(next)
}

fn flag_value<'a>(rest: &'a [OsString], i: usize, flag: &str) -> Result<&'a str, String> {
    match rest.get(i + 1).and_then(|arg| arg.to_str()) {
        Some(value) if !value.starts_with('-') => Ok(value),
        _ => Err(format!("{flag} 需要一个值")),
    }
}

/// 允许以负号开头的值（相机坐标、角度都可能为负）。
fn raw_value<'a>(rest: &'a [OsString], i: usize, flag: &str) -> Result<&'a str, String> {
    rest.get(i + 1)
        .and_then(|arg| arg.to_str())
        .ok_or_else(|| format!("{flag} 需要一个值"))
}

fn parse_radius(text: &str, flag: &str, min: i32, max: i32) -> Result<i32, String> {
    text.parse::<i32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| format!("{flag} 需要 {min} 到 {max} 的整数：{text}"))
}

fn parse_camera(expr: &str) -> Result<CameraSpec, String> {
    let parts: Vec<&str> = expr.split(',').map(str::trim).collect();
    if parts.len() != 5 {
        return Err(format!(
            "--camera 需要 x,y,z,yaw,pitch 五个数（角度用度）：{expr}"
        ));
    }
    let mut values = [0.0f32; 5];
    for (value, text) in values.iter_mut().zip(&parts) {
        *value = text
            .parse()
            .map_err(|_| format!("--camera 里的数无法解析：{text}"))?;
        if !value.is_finite() {
            return Err(format!("--camera 里有非有限数：{text}"));
        }
    }
    Ok(CameraSpec {
        position: [values[0], values[1], values[2]],
        yaw_degrees: values[3],
        pitch_degrees: values[4],
    })
}

fn parse_resolution(expr: &str) -> Result<(u32, u32), String> {
    let (width, height) = expr
        .split_once('x')
        .ok_or_else(|| format!("--resolution 需要 宽x高，例如 1920x1080：{expr}"))?;
    let parse = |text: &str| {
        text.parse::<u32>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| format!("--resolution 尺寸必须是正整数：{text}"))
    };
    Ok((parse(width.trim())?, parse(height.trim())?))
}

fn check(flags: &Flags, command: &str) -> Result<(), String> {
    let only = |used: bool, flag: &str, label: &str, allowed: &[&str]| {
        if !used || allowed.contains(&command) {
            Ok(())
        } else {
            Err(format!("{flag} 只能用于 {label}"))
        }
    };
    only(
        flags.metrics,
        "--metrics",
        "play / preview / open",
        &["play", "preview", "open"],
    )?;
    only(flags.force, "--force", "new", &["new"])?;
    only(
        flags.output.is_some(),
        "--output",
        "export rerun / capture",
        &["export", "capture"],
    )?;
    only(
        flags.export_step.is_some(),
        "--export-step",
        "export rerun",
        &["export"],
    )?;
    only(
        flags.overrides.mode.is_some(),
        "--mode",
        "new / set / capture",
        &["new", "set", "capture"],
    )?;
    only(flags.camera.is_some(), "--camera", "capture", &["capture"])?;
    only(flags.wait.is_some(), "--wait", "capture", &["capture"])?;
    only(flags.time.is_some(), "--time", "capture", &["capture"])?;
    only(
        flags.resolution.is_some(),
        "--resolution",
        "capture",
        &["capture"],
    )?;
    only(flags.no_post, "--no-post", "capture", &["capture"])?;
    only(flags.detail.is_some(), "--detail", "bake", &["bake"])?;
    only(flags.distance.is_some(), "--distance", "bake", &["bake"])?;
    Ok(())
}

fn no_arguments(rest: &[OsString], command: &str) -> Result<(), String> {
    match rest.first() {
        None => Ok(()),
        Some(extra) => Err(format!("{command} 不接受参数: {extra:?}")),
    }
}

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

fn single_name(rest: &[OsString], command: &str) -> Result<String, String> {
    if rest.len() != 1 {
        return Err(format!(
            "{command} 需要一个世界名：minecraft {command} <名字>"
        ));
    }
    rest[0]
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("世界名不是 UTF-8：{rest:?}"))
}

fn required_name(name: Option<String>, command: &str) -> Result<String, String> {
    name.ok_or_else(|| format!("{command} 需要世界名：minecraft {command} <名字> [选项]"))
}

fn unknown_command(command: &str) -> String {
    if command.starts_with('-') {
        return unknown_argument(command);
    }
    format!("未知命令: {command}\n\n运行 minecraft help 查看全部命令")
}

fn unknown_argument(arg: &str) -> String {
    let hint = match arg {
        "--preview" => "\n  预览请用命令：minecraft preview [<名字>] [选项]",
        "--rerun" | "--rerun-save" | "--rerun-step" => {
            "\n  导出请用：minecraft export rerun [<名字>] [--output <文件>] [--export-step <1..16>]"
        }
        _ if arg.starts_with('-') => {
            "\n  选项要写在命令后面，例如：minecraft play --seed 999"
        }
        _ => "",
    };
    format!("未知参数: {arg}{hint}\n\n运行 minecraft help 查看全部命令")
}

/// 执行不需要窗口的命令；游戏和预览返回交给 [`crate::app::App`] 的启动意图。
pub fn run(request: Request) -> Result<Option<Launch>, String> {
    match request {
        Request::Help(topic) => {
            println!("{}", help(topic.as_deref())?);
            Ok(None)
        }
        Request::List => {
            print_worlds();
            Ok(None)
        }
        Request::Maps => {
            print_maps();
            Ok(None)
        }
        Request::Show(name) => {
            let spec = WorldSpec::load(&name)?;
            print!("{}", describe(&name, &spec)?);
            Ok(None)
        }
        Request::Delete(name) => {
            let path = WorldSpec::delete(&name)?;
            println!("已删除世界 {name}: {}", path.display());
            Ok(None)
        }
        Request::New(edit) => {
            create(edit)?;
            Ok(None)
        }
        Request::Set(edit) => {
            update(edit)?;
            Ok(None)
        }
        Request::Play { open, metrics } => {
            let (spec, kind) = resolve(&open)?;
            Ok(Some(build(&open, spec, kind, LaunchMode::Play, metrics)))
        }
        Request::Preview { open, metrics } => {
            let (spec, kind) = resolve(&open)?;
            let profile = preview_profile(&spec, &kind, &open);
            Ok(Some(build(
                &open,
                spec,
                kind,
                LaunchMode::Preview(profile),
                metrics,
            )))
        }
        Request::Open { open, metrics } => {
            let (spec, kind) = resolve(&open)?;
            let mode = match spec.mode {
                WorldMode::Play => LaunchMode::Play,
                WorldMode::Preview => LaunchMode::Preview(spec.preview()),
            };
            Ok(Some(build(&open, spec, kind, mode, metrics)))
        }
        Request::Bake {
            open,
            detail,
            distance,
        } => {
            bake(open, detail, distance)?;
            Ok(None)
        }
        Request::Capture {
            open,
            output,
            wait,
            time,
            resolution,
            camera,
            post,
        } => {
            let (mut spec, kind) = resolve(&open)?;
            if open.overrides.mode.is_none() && kind.scene().is_some() {
                spec.mode = WorldSpec::default_mode(&kind);
            }
            let mode = match spec.mode {
                WorldMode::Play => LaunchMode::Play,
                WorldMode::Preview => LaunchMode::Preview(spec.preview()),
            };
            let mut launch = build(&open, spec, kind, mode, false);
            let capture = Capture {
                path: output,
                wait,
                time,
                size: resolution,
                camera,
                post,
            };
            launch.capture = Some(capture.clone());
            crate::capture::render(launch, capture)?;
            Ok(None)
        }
        Request::Export {
            open,
            output,
            step,
        } => {
            export(open, output, step)?;
            Ok(None)
        }
    }
}

/// 读出世界、应用这次运行的覆盖，并把固定地图真正加载出来。
fn resolve(open: &Open) -> Result<(WorldSpec, MapKind), String> {
    let mut spec = match &open.world {
        Some(name) => WorldSpec::load(name)?,
        None => WorldSpec::default(),
    };
    open.overrides.apply(&mut spec);
    let kind = spec.map_kind()?;
    Ok((spec, kind))
}

/// 预览用的档位。临时指定的固定地图按原样展示：手写场景默认用精确列，
/// 否则 4 格采样会把只有几个方块宽的草地整块跳过。
fn preview_profile(spec: &WorldSpec, kind: &MapKind, open: &Open) -> crate::preview::Preview {
    let mut profile = spec.preview();
    let map_from_overrides = open.world.is_none() || open.overrides.changes_map();
    if map_from_overrides
        && open.overrides.generation_step.is_none()
        && WorldSpec::scene_preview(kind)
    {
        profile.generation = ColumnStep::Exact;
    }
    profile
}

fn build(open: &Open, mut spec: WorldSpec, kind: MapKind, mode: LaunchMode, metrics: bool) -> Launch {
    // 有名字的世界第一次被打开时固定随机种子：否则每次启动都是另一张地图，缓存也无从复用。
    if let Some(name) = &open.world
        && spec.seed.is_none()
        && let Ok(seed) = random_seed()
    {
        spec.seed = Some(seed);
        match spec.save(name, true) {
            Ok(_) => log::info!("世界 {name} 固定随机种子 {seed}"),
            Err(err) => log::warn!("无法把随机种子写回世界文件: {err}"),
        }
    }
    Launch {
        map: open.selects_map().then_some(kind),
        seed: spec.seed,
        mode,
        metrics,
        world: open.world.clone(),
        capture: None,
    }
}

fn create(edit: Edit) -> Result<(), String> {
    let mut spec = WorldSpec::default();
    edit.overrides.apply(&mut spec);
    let kind = spec.map_kind()?;
    if edit.overrides.mode.is_none() {
        spec.mode = WorldSpec::default_mode(&kind);
    }
    if edit.overrides.generation_step.is_none() && WorldSpec::scene_preview(&kind) {
        spec.generation_step = ColumnStep::Exact;
    }
    // 世界一旦创建就固定种子；否则每次启动都是另一张地图，缓存也就无从复用。
    if spec.seed.is_none() {
        spec.seed = Some(random_seed()?);
    }
    let path = spec.save(&edit.name, edit.force)?;
    println!("已创建世界 {} → {}", edit.name, path.display());
    println!("  {}", summary(&spec));
    println!(
        "下一步：minecraft bake {}（预生成地形）或 minecraft play {}",
        edit.name, edit.name
    );
    Ok(())
}

fn random_seed() -> Result<u32, String> {
    getrandom::u32().map_err(|err| format!("无法获取随机种子: {err}"))
}

/// 按游戏内流式加载的精度分层预生成地形，写进 `worlds/<名字>/regions/`。
fn bake(open: Open, detail: Option<i32>, distance: Option<i32>) -> Result<(), String> {
    use std::time::Instant;

    let name = required_name(open.world.clone(), "bake")?;
    let (mut spec, kind) = resolve(&open)?;
    if kind.scene().is_some() {
        return Err(format!(
            "{name} 使用固定地图 {}，场景数据已经在 assets/scenes，不需要预生成",
            kind.name()
        ));
    }
    let seed = match spec.seed {
        Some(seed) => seed,
        None => random_seed()?,
    };
    if spec.seed != Some(seed) {
        spec.seed = Some(seed);
        spec.save(&name, true)?;
        println!("已把随机种子固定为 {seed} 并写回世界文件");
    }
    let settings = crate::config::load_settings(crate::config::SETTINGS_FILE.as_ref());
    let detail = detail.unwrap_or(settings.detail);
    let distance = distance.unwrap_or(settings.distance);
    if detail < 1 || distance <= detail || distance > 256 {
        return Err(format!(
            "预生成范围无效：detail={detail}, distance={distance}（需要 1 ≤ detail < distance ≤ 256）"
        ));
    }
    let layout = crate::lod::LodLayout::from_chunk_radii(detail, distance);

    let store = ChunkStore::open(&name, seed)?;
    let cache = ChunkStore::dir(&name, seed)?.join("regions");
    let mut world =
        crate::world::World::with_store(crate::config::terrain(seed), kind.clone(), store);
    let camera = crate::camera::Camera::default();
    let center = crate::world::coords::ChunkPos::from_block(
        camera.position.x as i32,
        camera.position.z as i32,
    );
    println!(
        "开始预生成 {name}：种子 {seed}，全细节 {detail} 区块（{} 方块），总半径 {distance} 区块（{} 方块），出生区块 ({}, {})",
        layout.detail_blocks(),
        layout.distance_blocks(),
        center.x, center.z
    );
    let started = Instant::now();
    let mut last_report = 0usize;
    let stats = world.bake(
        center,
        layout.detail_blocks(),
        layout.distance_blocks(),
        |done, total| {
        if done == total || done - last_report >= 1024 {
            last_report = done;
            println!(
                "  {done}/{total} 区块  {:.1}s",
                started.elapsed().as_secs_f32()
            );
        }
    },
    );
    println!(
        "预生成完成：{} 区块（完整 {} / 远处列数据 {}），耗时 {:.1}s",
        stats.chunks,
        stats.full,
        stats.surface,
        started.elapsed().as_secs_f32()
    );
    println!("缓存目录: {}", cache.display());
    println!("下一步：minecraft play {name}");
    Ok(())
}

fn update(edit: Edit) -> Result<(), String> {
    let mut spec = WorldSpec::load(&edit.name)?;
    edit.overrides.apply(&mut spec);
    let kind = spec.map_kind()?;
    if edit.overrides.changes_map() {
        if edit.overrides.mode.is_none() {
            spec.mode = WorldSpec::default_mode(&kind);
        }
        if edit.overrides.generation_step.is_none() && WorldSpec::scene_preview(&kind) {
            spec.generation_step = ColumnStep::Exact;
        }
    }
    let path = spec.save(&edit.name, true)?;
    println!("已更新世界 {} → {}", edit.name, path.display());
    println!("  {}", summary(&spec));
    Ok(())
}

fn summary(spec: &WorldSpec) -> String {
    let source = match &spec.map {
        Some(map) => format!("固定地图 {map}"),
        None => format!("算法 {}", spec.algorithm.name()),
    };
    let seed = spec.seed.map_or_else(|| "random".into(), |seed| seed.to_string());
    format!(
        "{} | {source} | seed {seed} | 预览 {} 步长 {}",
        spec.mode.name(),
        spec.size,
        spec.generation_step.step()
    )
}

fn describe(name: &str, spec: &WorldSpec) -> Result<String, String> {
    let path = WorldSpec::path(name)?;
    let bytes = std::fs::metadata(&path).map_or(0, |meta| meta.len());
    let source = match &spec.map {
        Some(map) => format!("固定地图 {map}"),
        None => format!("算法 {}", spec.algorithm.name()),
    };
    let seed = spec.seed.map_or_else(|| "random".into(), |seed| seed.to_string());
    let cache = match spec.seed {
        Some(seed) if ChunkStore::exists(name, seed) => {
            format!("已预生成（{}）", ChunkStore::dir(name, seed)?.display())
        }
        Some(_) => "未预生成（play 时边跑边写）".to_string(),
        None => "未预生成（还没有固定种子）".to_string(),
    };
    Ok(format!(
        "世界 {name}\n  文件: {}（{bytes} 字节，二进制）\n  打开: {}\n  生成: {source}\n  种子: {seed}\n  预览: {}，采样步长 {}\n  地形缓存: {cache}\n",
        path.display(),
        spec.mode.name(),
        spec.size,
        spec.generation_step.step()
    ))
}

fn print_worlds() {
    let names = WorldSpec::names();
    if names.is_empty() {
        println!("还没有世界。用 minecraft new <名字> 创建，例如：");
        println!("  minecraft new hills --seed 999");
        return;
    }
    println!("worlds/ 下的世界（共 {} 个）：", names.len());
    for name in names {
        match WorldSpec::load(&name) {
            Ok(spec) => println!("  {name:<16} {}", summary(&spec)),
            Err(err) => println!("  {name:<16} <读取失败: {err}>"),
        }
    }
}

fn print_maps() {
    println!("世界生成算法（--algorithm）：");
    for algorithm in Algorithm::ALL {
        println!("  {:<16}{}", algorithm.name(), algorithm.description());
    }
    println!("\n固定地图（--map）：");
    let scenes = crate::world::scene::Scene::names();
    if scenes.is_empty() {
        println!("  （assets/scenes 为空）");
    }
    for name in scenes {
        println!("  {name:<16}assets/scenes/{name}.scene");
    }
    println!("\n固定地图由 tools/scenes 下的脚本生成，格式见 README。");
}

#[cfg(feature = "rerun")]
fn export(open: Open, output: Option<PathBuf>, step: Option<usize>) -> Result<(), String> {
    use crate::world::viz::{self, VizOutput};
    use std::time::Instant;

    let (spec, kind) = resolve(&open)?;
    let mut profile = preview_profile(&spec, &kind, &open);
    let seed = match profile.seed {
        Some(seed) => seed,
        None => getrandom::u32().map_err(|err| format!("无法获取随机地图种子: {err}"))?,
    };
    profile.seed = Some(seed);

    let started = Instant::now();
    let world = crate::world::World::preview(crate::config::terrain(seed), kind, profile);
    let generation_ms = started.elapsed().as_secs_f64() * 1000.0;

    let viz_output = match &output {
        Some(path) => VizOutput::Save(path.clone()),
        None => VizOutput::Spawn,
    };
    viz::log_preview(&world, seed, profile, viz_output, step, generation_ms)
        .map_err(|err| format!("Rerun 导出失败: {err}"))?;

    let target = match &output {
        Some(path) => path.display().to_string(),
        None => "Rerun Viewer".to_string(),
    };
    let mesh = step.map_or_else(
        || format!("跟随生成步长 {}", profile.generation.step()),
        |step| step.to_string(),
    );
    println!(
        "已导出到 {target}：seed {seed}，{} 个区块，网格步长 {mesh}",
        world.loaded_count()
    );
    Ok(())
}

#[cfg(not(feature = "rerun"))]
fn export(_open: Open, _output: Option<PathBuf>, _step: Option<usize>) -> Result<(), String> {
    Err("当前构建没有启用 Rerun。请改用：\n  cargo run --release --features rerun -- export rerun [<名字>] [--output <文件>]".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Request, String> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        super::parse(&args)
    }

    fn open(world: Option<&str>, overrides: Overrides) -> Open {
        Open {
            world: world.map(str::to_owned),
            overrides,
        }
    }

    #[test]
    fn bare_invocation_plays_with_settings_driven_algorithm() {
        assert_eq!(
            parse(&[]).unwrap(),
            Request::Play {
                open: Open::default(),
                metrics: false
            }
        );
        let open = open(None, Overrides::default());
        let (spec, kind) = resolve(&open).unwrap();
        let launch = build(&open, spec, kind, LaunchMode::Play, false);
        assert_eq!(launch.map, None, "没有指定来源时交给 settings.json");
    }

    #[test]
    fn play_and_preview_accept_world_parameters() {
        let parsed = parse(&["play", "--seed", "999", "--algorithm", "generation-lod"]).unwrap();
        assert_eq!(
            parsed,
            Request::Play {
                open: open(
                    None,
                    Overrides {
                        seed: Seed::Fixed(999),
                        algorithm: Some(Algorithm::GenerationLod),
                        ..Default::default()
                    }
                ),
                metrics: false,
            }
        );
        let parsed = parse(&["preview", "hills", "--size", "10x", "--generation-step", "1"]).unwrap();
        assert_eq!(
            parsed,
            Request::Preview {
                open: open(
                    Some("hills"),
                    Overrides {
                        size: Some(Size::parse("10x").unwrap()),
                        generation_step: Some(ColumnStep::Exact),
                        ..Default::default()
                    }
                ),
                metrics: false,
            }
        );
        let parsed = parse(&["preview", "--seed", "random", "--map", "none"]).unwrap();
        let Request::Preview { open: request, .. } = parsed else {
            panic!("expected preview");
        };
        assert_eq!(request.overrides.seed, Seed::Random);
        assert_eq!(request.overrides.map, Map::None);
    }

    #[test]
    fn new_and_set_persist_world_parameters() {
        let parsed = parse(&[
            "new", "hills", "--seed", "42", "--algorithm", "generation-lod", "--mode", "preview",
            "--size", "4x", "--generation-step", "2", "--force",
        ])
        .unwrap();
        assert_eq!(
            parsed,
            Request::New(Edit {
                name: "hills".into(),
                overrides: Overrides {
                    seed: Seed::Fixed(42),
                    algorithm: Some(Algorithm::GenerationLod),
                    mode: Some(WorldMode::Preview),
                    size: Some(Size::parse("4x").unwrap()),
                    generation_step: Some(ColumnStep::Two),
                    ..Default::default()
                },
                force: true,
            })
        );
        assert_eq!(
            parse(&["set", "hills", "--mode", "preview"]).unwrap(),
            Request::Set(Edit {
                name: "hills".into(),
                overrides: Overrides {
                    mode: Some(WorldMode::Preview),
                    ..Default::default()
                },
                force: false,
            })
        );
        assert!(parse(&["new"]).is_err());
        assert!(parse(&["new", "a", "b"]).is_err());
    }

    #[test]
    fn export_requires_rerun_and_accepts_output() {
        let parsed = parse(&[
            "export", "rerun", "hills", "--output", "hills.rrd", "--export-step", "8",
        ])
        .unwrap();
        assert_eq!(
            parsed,
            Request::Export {
                open: open(Some("hills"), Overrides::default()),
                output: Some(PathBuf::from("hills.rrd")),
                step: Some(8),
            }
        );
        assert!(parse(&["export"]).is_err());
        assert!(parse(&["export", "gltf"]).is_err());
        assert!(parse(&["export", "rerun", "--export-step", "17"]).is_err());
    }

    #[test]
    fn options_are_rejected_in_the_wrong_command() {
        assert!(parse(&["new", "hills", "--metrics"]).is_err());
        assert!(parse(&["play", "--mode", "preview"]).is_err());
        assert!(parse(&["play", "--output", "x.rrd"]).is_err());
        assert!(parse(&["open", "--mode", "play"]).is_err());
        assert!(parse(&["list", "--metrics"]).is_err());
        assert!(parse(&["open"]).is_err());
        assert!(parse(&["show"]).is_err());
    }

    #[test]
    fn old_flag_only_style_points_at_the_new_commands() {
        let err = parse(&["--seed", "999"]).unwrap_err();
        assert!(err.contains("未知参数") && err.contains("minecraft play --seed"));
        let err = parse(&["--preview"]).unwrap_err();
        assert!(err.contains("minecraft preview"));
        let err = parse(&["--rerun"]).unwrap_err();
        assert!(err.contains("minecraft export rerun"));
        assert!(parse(&["--map", "natural"]).is_err());
        assert!(parse(&["fly"]).unwrap_err().contains("未知命令"));
        assert!(parse(&["--metrics=1"]).is_err());
    }

    #[test]
    fn help_covers_every_command() {
        assert!(overview().contains("minecraft preview"));
        for command in COMMANDS {
            let text = help(Some(command)).unwrap();
            assert!(text.contains(command), "{command}");
        }
        assert!(help(Some("fly")).is_err());
        assert_eq!(parse(&["--help"]).unwrap(), Request::Help(None));
        assert_eq!(parse(&["play", "--help"]).unwrap(), Request::Help(Some("play".into())));
        assert_eq!(
            parse(&["preview", "hills", "--help"]).unwrap(),
            Request::Help(Some("preview".into()))
        );
        assert!(parse(&["help", "a", "b"]).is_err());
    }

    #[test]
    fn bake_parses_precision_overrides() {
        let parsed = parse(&["bake", "hills", "--detail", "8", "--distance", "64"]).unwrap();
        assert_eq!(
            parsed,
            Request::Bake {
                open: open(Some("hills"), Overrides::default()),
                detail: Some(8),
                distance: Some(64),
            }
        );
        assert!(parse(&["bake"]).is_err());
        assert!(parse(&["bake", "hills", "--detail", "0"]).is_err());
        assert!(parse(&["bake", "hills", "--distance", "1"]).is_err());
        assert!(parse(&["play", "--detail", "8"]).is_err());
        assert!(parse(&["bake", "hills", "--time", "noon"]).is_err());
    }

    #[test]
    fn capture_parses_headless_options() {
        let parsed = parse(&[
            "capture",
            "hills",
            "--mode",
            "preview",
            "--camera",
            "-10,80,-5,45,-20",
            "--wait",
            "1.5",
            "--resolution",
            "1920x1080",
            "--output",
            "shot.png",
            "--no-post",
        ])
        .unwrap();
        assert_eq!(
            parsed,
            Request::Capture {
                open: open(
                    Some("hills"),
                    Overrides {
                        mode: Some(WorldMode::Preview),
                        ..Default::default()
                    }
                ),
                output: PathBuf::from("shot.png"),
                wait: 1.5,
                time: None,
                resolution: (1920, 1080),
                camera: Some(CameraSpec {
                    position: [-10.0, 80.0, -5.0],
                    yaw_degrees: 45.0,
                    pitch_degrees: -20.0,
                }),
                post: false,
            }
        );

        let parsed = parse(&["capture"]).unwrap();
        let Request::Capture {
            output,
            wait,
            resolution,
            camera,
            post,
            ..
        } = parsed
        else {
            panic!("expected capture");
        };
        assert_eq!(
            (output, wait, resolution, camera, post),
            (PathBuf::from("captures/capture.png"), 2.0, (1280, 720), None, true)
        );
        assert!(parse(&["capture", "--resolution", "0x720"]).is_err());
        assert!(parse(&["capture", "--camera", "1,2,3"]).is_err());
        assert!(parse(&["play", "--camera", "1,2,3,4,5"]).is_err());
        assert!(parse(&["play", "--wait", "1"]).is_err());
        assert!(parse(&["play", "--time", "noon"]).is_err());
        assert!(parse(&["capture", "--time", "1800"]).is_err());
        let Request::Capture { time, .. } = parse(&["capture", "--time", "noon"]).unwrap() else {
            panic!("expected capture");
        };
        assert_eq!(time, Some(crate::render::time_at_elevation(90.0, true)));
        assert!(parse(&["capture", "--metrics"]).is_err());
    }

    #[test]
    fn scene_preview_flag_infers_the_default_open_mode() {
        let mut spec = WorldSpec::default();
        spec.map = Some("grass-parallax".into());
        let kind = spec.map_kind().unwrap();
        assert_eq!(WorldSpec::default_mode(&kind), WorldMode::Preview);
        assert_eq!(
            WorldSpec::default_mode(&MapKind::Natural),
            WorldMode::Play
        );
    }

    #[test]
    fn previewing_a_handmade_scene_keeps_exact_columns() {
        let request = open(
            None,
            Overrides {
                map: Map::Named("grass-parallax".into()),
                ..Default::default()
            },
        );
        let (spec, kind) = resolve(&request).unwrap();
        assert_eq!(
            preview_profile(&spec, &kind, &request).generation,
            ColumnStep::Exact
        );

        let coarse = open(
            None,
            Overrides {
                map: Map::Named("grass-parallax".into()),
                generation_step: Some(ColumnStep::Four),
                ..Default::default()
            },
        );
        let (spec, kind) = resolve(&coarse).unwrap();
        assert_eq!(
            preview_profile(&spec, &kind, &coarse).generation,
            ColumnStep::Four,
            "显式步长优先"
        );
    }
}
