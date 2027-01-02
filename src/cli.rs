//! 命令行：把参数解析成明确的命令；不需要窗口的部分（世界文件、列表、导出）也在这里执行。
//!
//! 结构固定为「命令 + 世界名 + 选项」：命令决定做什么（新建 / 修改 / 游戏 / 导出），
//! 世界名决定用哪份配置，选项只覆盖这次运行。这样每个行为都能在命令行上说清楚，
//! 而不是靠几个散落的开关互相推断。

use std::ffi::OsString;
use std::path::PathBuf;

use crate::launch::{BiomeOverride, CameraSpec, Capture, Entry, Launch};
use crate::world::maintenance::{self, Action as Maintenance};
use crate::world::spec::WorldSpec;
use crate::world::terrain::Biome;
use crate::world::{Algorithm, CacheKey, ChunkStore, MapKind};

const USAGE: &str = "\
用法：
  minecraft [--runtime-log]                  打开标题主界面（创建 / 加载 / 设置存档）
  minecraft help [<命令>]                    显示帮助；给出命令名时只看该命令
  minecraft new <名字> [选项]                创建世界并写入 worlds/<名字>.world
  minecraft set <名字> [选项]                修改已有世界的参数
  minecraft show <名字>                      查看世界存档（二进制）和地形缓存状态
  minecraft storage <名字>                   查看世界库、缓存和快照占用及快照编号
  minecraft backup <名字>                    退出世界后备份体素和进度
  minecraft restore <名字> --snapshot <编号>  先备份当前世界，再恢复指定快照
  minecraft clear-cache <名字>               清理可重建的 SQLite 远景缓存
  minecraft list                             列出 worlds/ 里的世界
  minecraft maps                             列出生成算法和可加载的固定地图
  minecraft roster [选项]                    创建或同步 v2 资源包名单（默认 assets/pbr/materials.sqlite）
  minecraft models [模型.glb]               校验内置 glTF 模型，或按文件名对应的方块校验单个 .glb
  minecraft pack <import|list|check|export|export-model>  管理 v2 SQLite 资源包、模型和贴图
  minecraft delete <名字>                    删除世界参数、体素、进度和缓存
  minecraft play [<名字>] [选项]             以游戏模式打开；省略名字表示临时世界
  minecraft open <名字>                      加载已保存的世界
  minecraft bake <名字> [选项]               预生成地形写入 worlds/<名字>/
  minecraft capture [<名字>] [选项]          无窗口渲染一帧并写成 PNG
  minecraft export rerun [<名字>] [选项]     把地形导出到 Rerun，不打开窗口

世界参数（play / open / export / new / set / bake / capture 通用）：
  --seed <整数|random>        世界种子 0..4294967295；运行时指定 random 只对本次生效
  --algorithm <算法>          世界生成算法：natural（默认）、superflat
  --map <地图|none>           载入固定地图，优先于 --algorithm；none 清除固定地图
  --height <512|1024|2048>    世界高度（方块），默认 2048
  --biome <群系|none>         只生成指定群系：plains/desert/karst/alpine/volcanic/steppe/forest/marsh/badlands；none 恢复气候分布

运行与导出：
  --runtime-log               写入独立的运行诊断日志 logs/runtime-*.log，可与 --metrics 同用
  --metrics                   显示性能曲线，并每秒写一行到 metrics/run-<时间戳>.csv
  --force                     覆盖已有世界文件，只对 new 生效
  --output <文件>             写入文件（export 的 .rrd、capture 的 .png 或 roster 的 .sqlite）
  --export-step <1..16>       导出网格采样步长，默认 1，向上取整到 2 的幂

预生成（bake）：
  --detail <区块>             近处全细节半径（区块 ×16 方块），默认取 settings.json 的 detail
  --distance <区块>           预生成半径（区块 ×16 方块），默认取 settings.json 的 distance

截图（capture，全部无窗口）：
  --output <文件.png>         默认 captures/capture.png
  --wait <秒>                 先渲染/流式加载多久再取帧，默认 2
  --converge                  等待远景瓦片收敛，--wait 作为超时时间并输出收敛报告
  --flight-x <单程秒数>       预热后沿 +X 往返，模拟每秒 60 帧、64 格，每秒保存一张 PNG
  --converge-frame            等待地形网格覆盖与加载队列连续 10 帧稳定，--wait 为超时秒数
  --time <秒|别名>            固定太阳时刻（day/noon/sunset/night/midnight/sunrise），默认用上午光照
  --resolution <宽>x<高>      输出尺寸，默认 1280x720
  --camera <x,y,z,yaw,pitch>  观察位置与朝向，角度用度；省略则用地图默认相机
  --no-post                   关闭 HDR 后处理，输出原始光照

play / export 里给出的参数只影响这次运行；要长期保存请用 set。
";

const COMMON: &str = "\
按键：
  游戏：左键抓鼠标；Space 跳跃，下落或自由飞行时按 Space 展开鞘翅；双击 Space 自由飞行；
        自由飞行按住左 Ctrl 加速，按住 R 长途飞行（128 格/秒）；
        进入世界先显示加载界面，完成出生点地形/网格与缓存准备后再开始操作；
        鞘翅由鼠标控制航向和俯仰，俯冲加速、抬头减速换高度，落地或撞墙收翼；
        游泳时按住 Space 上浮，左 Shift 下潜；
        F4 以当前第一人称视角进入/退出游离观察；Esc 打开暂停菜单（设置、保存并返回标题）。
  显示：在 Settings 或 Esc 菜单打开 Lighting，按 1/2/3 选经典、增强或 Mellow Display；
        F7 切换经典与上次的增强方案，增强时 P 切换视差、O 切换 PBR，F3 调试面板，F6 性能曲线。

环境变量：
  MC_STAGE / MC_METRICS_DIR / MC_ANISOTROPY / MC_VIEW_RADIUS / MC_LOAD_RADIUS / MC_FAR_RADIUS / MC_PERSISTENCE /
  MC_WOBBLE / MC_BIOME / MC_NO_GREEDY / MC_OCCLUSION / MC_NO_SHADOWS / MC_NO_VSYNC / MC_MODE /
  MC_RESOURCE_PACK / MC_LIGHTING (classic / enhanced / mellow)
  MC_AERIAL_PERSPECTIVE (on / off；关闭所有距离雾与地平线大气透视)
  MC_ATMOSPHERE (auto / clear / overcast / mist / ground / fog / storm / off)
  MC_CLOUD_DEBUG (off 默认显示 / none 仅隐藏天空盒云层，保留天气)

示例：
  minecraft new lab --algorithm superflat --height 512
  minecraft new hills --seed 999 --algorithm natural
  minecraft play hills --metrics
  minecraft export rerun hills --output hills.rrd
";

const COMMANDS: &[&str] = &[
    "help",
    "new",
    "set",
    "show",
    "list",
    "maps",
    "roster",
    "models",
    "pack",
    "delete",
    "play",
    "open",
    "bake",
    "capture",
    "export",
    "storage",
    "backup",
    "restore",
    "clear-cache",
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
        "new" => {
            "用法：minecraft new <名字> [选项]\n\n\
创建世界并写入 worlds/<名字>.world（紧凑二进制存档）。已有同名文件时报错，加 --force 覆盖。\n\
可用选项：世界参数、--force。"
        }
        "set" => {
            "用法：minecraft set <名字> [选项]\n\n\
读出已有世界、应用给出的参数后写回；没提到的字段保持不变。\n\
可用选项：世界参数。"
        }
        "show" => "用法：minecraft show <名字>\n\n读出二进制存档并打印可读摘要。",
        "list" => "用法：minecraft list\n\n列出 worlds/ 里每个世界的生成来源、种子和高度。",
        "maps" => "用法：minecraft maps\n\n列出可用的世界生成算法和 assets/scenes 里的固定地图。",
        "models" => {
            "用法：minecraft models [模型.glb]\n\n不带参数时校验内置的标准 glTF 2.0 模型。给出 .glb 时按文件名取方块 ID，\n检查网格、UV、材质名、节点原点、collision/selection 交互框和 KHR_lights_punctual 点光源是否符合该方块的注册规则。\n示例：minecraft models exports/torch.glb"
        }
        "pack" => {
            "用法：\n  \
minecraft pack import <包.sqlite> <源目录>\n  \
minecraft pack import <包.sqlite> <源文件> --as <逻辑路径>\n  \
minecraft pack list <包.sqlite>\n  \
minecraft pack check <包.sqlite>\n  \
minecraft pack check --combine <底包.sqlite> [<覆盖包.sqlite> ...]\n  \
minecraft pack check --embedded\n  \
minecraft pack export <包.sqlite> <输出目录> [--path <逻辑路径>]\n  \
minecraft pack export-model <输出目录> <models/blocks/方块.glb> <底包.sqlite> [<覆盖包.sqlite> ...]\n\n\
管理 v2 标准文件 SQLite 资源包（SQLAR 未压缩普通文件子集）：按规范相对路径原样存取 .glb 与 .png，\n\
check 检查单包结构与原件，check --combine 按显式叠加顺序校验模型覆盖、完整材质引用与面绑定，\n\
check --embedded 校验单文件发行版内嵌的资源包与固定场景，\n\
export-model 从组合中导出模型原件及其相对 URI 引用的贴图（内嵌图片随 GLB 保留）。\n\
示例：\n  \
minecraft pack import base.sqlite assets_dir\n  \
minecraft pack check base.sqlite\n  \
minecraft pack check --combine base.sqlite wood.sqlite\n  \
minecraft pack export-model out models/blocks/door.glb base.sqlite wood.sqlite"
        }
        "roster" => {
            "用法：minecraft roster [--output <文件.sqlite>]\n\n\
创建或同步 v2 SQLite 资源包，默认维护 assets/pbr/materials.sqlite。\n\
补齐 block_roster、更新透明度资格并刷新 model_roster；保留已有绑定、附加方块与 GLB/PNG 原件。\n\
不升级 v1 旧库。请先备份原库和制作工程，再指定新路径并用 pack import 重新发布。\n\n\
示例：\n  minecraft roster\n  minecraft roster --output base.sqlite\n  minecraft pack import base.sqlite assets_dir"
        }
        "storage" => "minecraft storage <名字>\n\n列出世界库、缓存库和备份大小及快照编号。",
        "backup" => {
            "minecraft backup <名字>\n\n退出世界后备份并校验世界库。请另行保留 .world 参数文件。"
        }
        "restore" => {
            "minecraft restore <名字> --snapshot <编号>\n\n退出世界后，用 storage 查看编号。先保留当前快照，再恢复同一世界的体素和进度。"
        }
        "clear-cache" => {
            "minecraft clear-cache <名字>\n\n退出世界后仅清理 cache.sqlite 及其日志，保留体素、进度和预生成文件。"
        }
        "delete" => "minecraft delete <名字>\n\n删除世界参数、体素、进度和缓存，保留独立备份。",
        "play" => {
            "用法：minecraft play [<名字>] [选项]\n\n\
流式加载、无限世界的游戏模式。省略名字时不读世界文件，默认使用自然地形。\n\n\
可用选项：世界参数、--metrics、--runtime-log。"
        }
        "open" => {
            "用法：minecraft open <名字> [选项]\n\n\
读世界文件，进入游戏。\n\n\
可用选项：世界参数、--metrics、--runtime-log。"
        }
        "bake" => {
            "用法：minecraft bake <名字> [--detail <区块>] [--distance <区块>]\n\n\
按流式世界的加载范围预生成精确地表列，\n\
写进 worlds/<名字>/<缓存身份>/regions/。完成后再 play 直接读缓存，不再重新计算地形。\n\
仅存档没有种子且未传 --seed 时，才会固定并写回种子；缓存按种子、高度、算法和有效噪声参数隔离。\n\n\
可用选项：世界参数、--detail、--distance。"
        }
        "export" => {
            "用法：minecraft export rerun [<名字>] [选项]\n\n\
无窗口地生成原点周围 256 × 256 方块的地形并导出到 Rerun，需要 --features rerun 构建。\n\
省略 --output 时启动 Viewer；给出 --output 时只写 .rrd。\n\n\
可用选项：世界参数、--output、--export-step。"
        }
        "capture" => {
            "用法：minecraft capture [<名字>] [选项]\n\n\
无窗口渲染一帧并写成 PNG：不创建窗口、不显示画面，直接读回离屏纹理。\n\
--camera 的位置单位是方块，yaw/pitch 用度；省略时使用地图的默认相机。\n\n\
--flight-x 指定单程秒数，起点预热后每秒编号截图，返回起点时写入 --output。\n\n\
可用选项：世界参数、--output、--flight-x、--wait、--time、--resolution、--camera、--no-post、--converge、--converge-frame。"
        }
        _ => {
            return Err(format!(
                "未知命令: {topic}\n\n运行 minecraft help 查看全部命令"
            ));
        }
    };
    Ok(format!("{text}\n\n{COMMON}"))
}

#[derive(Debug, PartialEq)]
pub enum Request {
    Menu {
        runtime_log: bool,
    },
    Help(Option<String>),
    List,
    Maps,
    Models(Option<PathBuf>),
    Pack(PackAction),
    Roster {
        output: Option<PathBuf>,
    },
    Show(String),
    Maintenance(String, Maintenance),
    Delete(String),
    New(Edit),
    Set(Edit),
    Play {
        open: Open,
        metrics: bool,
        runtime_log: bool,
    },
    Open {
        open: Open,
        metrics: bool,
        runtime_log: bool,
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
        converge: bool,
        converge_frame: bool,
        flight_x: Option<u16>,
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
    fn biome(&self, spec: &WorldSpec) -> BiomeOverride {
        if spec.algorithm == Algorithm::Superflat {
            return BiomeOverride::Clear;
        }
        match self.overrides.biome {
            BiomeChoice::Auto => BiomeOverride::Clear,
            BiomeChoice::Forced(biome) => BiomeOverride::Force(biome),
            BiomeChoice::Unchanged => spec
                .biome
                .map_or(BiomeOverride::Default, BiomeOverride::Force),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Edit {
    pub name: String,
    pub overrides: Overrides,
    pub force: bool,
}

#[derive(Debug, PartialEq)]
pub enum PackAction {
    Import {
        pack: PathBuf,
        source: PathBuf,
        logical_path: Option<String>,
    },
    List {
        pack: PathBuf,
    },
    Check {
        pack: PathBuf,
    },
    CheckCombined {
        packs: Vec<PathBuf>,
    },
    CheckEmbedded,
    Export {
        pack: PathBuf,
        output_dir: PathBuf,
        logical_path: Option<String>,
    },
    ExportModel {
        output_dir: PathBuf,
        model: String,
        packs: Vec<PathBuf>,
    },
}

#[derive(Debug, Default, PartialEq)]
pub struct Overrides {
    pub seed: Seed,
    pub algorithm: Option<Algorithm>,
    pub map: Map,
    pub height: Option<u16>,
    pub biome: BiomeChoice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BiomeChoice {
    #[default]
    Unchanged,
    Auto,
    Forced(Biome),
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
        if let Some(height) = self.height {
            spec.height = height;
        }
        match self.biome {
            BiomeChoice::Unchanged => {}
            BiomeChoice::Auto => spec.biome = None,
            BiomeChoice::Forced(biome) => spec.biome = Some(biome),
        }
        if spec.algorithm == Algorithm::Superflat {
            spec.biome = None;
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Flags {
    overrides: Overrides,
    metrics: bool,
    runtime_log: bool,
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
    converge: bool,
    converge_frame: bool,
    flight_x: Option<u16>,
}

pub fn parse(args: &[OsString]) -> Result<Request, String> {
    let Some(first) = args.first() else {
        return Ok(Request::Menu { runtime_log: false });
    };
    let command = first.to_str().ok_or("命令不是 UTF-8")?;
    let rest = &args[1..];
    if COMMANDS.contains(&command) && rest.iter().filter_map(|arg| arg.to_str()).any(is_help_flag) {
        return Ok(Request::Help(Some(command.to_owned())));
    }
    match command {
        "--runtime-log" if rest.is_empty() => Ok(Request::Menu { runtime_log: true }),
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
        "models" => match rest {
            [] => Ok(Request::Models(None)),
            [path] if !path.to_string_lossy().starts_with('-') => {
                Ok(Request::Models(Some(path.into())))
            }
            _ => Err("请使用 minecraft models [模型.glb]".into()),
        },
        "pack" => parse_pack_command(rest),
        "roster" => {
            let (world, flags) = parse_flags(rest)?;
            if let Some(extra) = world {
                return Err(format!(
                    "roster 不接受位置参数: {extra}；指定名单路径请用 --output <文件>"
                ));
            }
            if flags.overrides != Overrides::default() {
                return Err("roster 不接受世界生成参数".into());
            }
            check(&flags, command)?;
            Ok(Request::Roster {
                output: flags.output,
            })
        }
        "storage" | "backup" | "clear-cache" => {
            let action = match command {
                "storage" => Maintenance::Storage,
                "backup" => Maintenance::Backup,
                _ => Maintenance::ClearCache,
            };
            Ok(Request::Maintenance(single_name(rest, command)?, action))
        }
        "restore" => {
            if rest.len() != 3 || rest[1] != "--snapshot" {
                return Err("请使用 minecraft restore <名字> --snapshot <编号>".into());
            }
            let id = rest[2]
                .to_str()
                .filter(|s| maintenance::valid_snapshot(s))
                .ok_or("请用 minecraft storage <名字> 查看快照编号")?;
            Ok(Request::Maintenance(
                single_name(&rest[..1], command)?,
                Maintenance::Restore(id.into()),
            ))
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
                runtime_log: flags.runtime_log,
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
                runtime_log: flags.runtime_log,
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
                converge: flags.converge,
                converge_frame: flags.converge_frame,
                flight_x: flags.flight_x,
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
        "--runtime-log" => flags.runtime_log = true,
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
        "--height" => {
            let height = crate::units::parse_world_height(value(arg)?)?;
            flags.overrides.height = Some(u16::try_from(height).expect("世界高度不超过 u16"));
            next += 1;
        }
        "--biome" => {
            let name = value(arg)?;
            flags.overrides.biome = match name {
                "none" | "auto" => BiomeChoice::Auto,
                _ => BiomeChoice::Forced(Biome::named(name).ok_or_else(|| {
                    format!(
                        "--biome 需要 plains/desert/karst/alpine/volcanic/steppe/forest/marsh/badlands 或 none：{name}"
                    )
                })?),
            };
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
        "--flight-x" => {
            let seconds = value(arg)?;
            flags.flight_x = Some(
                seconds
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("--flight-x 需要正整数秒数：{seconds}"))?,
            );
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
        "--converge" => flags.converge = true,
        "--converge-frame" => flags.converge_frame = true,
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
        flags.runtime_log,
        "--runtime-log",
        "play / open",
        &["play", "open"],
    )?;
    only(flags.metrics, "--metrics", "play / open", &["play", "open"])?;
    only(flags.force, "--force", "new", &["new"])?;
    only(
        flags.output.is_some(),
        "--output",
        "export rerun / capture / roster",
        &["export", "capture", "roster"],
    )?;
    only(
        flags.export_step.is_some(),
        "--export-step",
        "export rerun",
        &["export"],
    )?;
    only(flags.camera.is_some(), "--camera", "capture", &["capture"])?;
    only(
        flags.flight_x.is_some(),
        "--flight-x",
        "capture",
        &["capture"],
    )?;
    only(flags.wait.is_some(), "--wait", "capture", &["capture"])?;
    only(flags.time.is_some(), "--time", "capture", &["capture"])?;
    only(
        flags.resolution.is_some(),
        "--resolution",
        "capture",
        &["capture"],
    )?;
    only(flags.no_post, "--no-post", "capture", &["capture"])?;
    only(flags.converge, "--converge", "capture", &["capture"])?;
    only(
        flags.converge_frame,
        "--converge-frame",
        "capture",
        &["capture"],
    )?;
    if flags.converge && flags.converge_frame {
        return Err("--converge 和 --converge-frame 只能指定一个".into());
    }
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
        "--rerun" | "--rerun-save" | "--rerun-step" => {
            "\n  导出请用：minecraft export rerun [<名字>] [--output <文件>] [--export-step <1..16>]"
        }
        _ if arg.starts_with('-') => "\n  选项要写在命令后面，例如：minecraft play --seed 999",
        _ => "",
    };
    format!("未知参数: {arg}{hint}\n\n运行 minecraft help 查看全部命令")
}

impl Request {
    pub fn runtime_log(&self) -> bool {
        match self {
            Self::Menu { runtime_log }
            | Self::Play { runtime_log, .. }
            | Self::Open { runtime_log, .. } => *runtime_log,
            _ => false,
        }
    }
}

/// Load the entire library before any world or render worker can cache a block lookup.
pub fn start(
    request: Request,
) -> Result<Option<(Launch, crate::texture::MaterialLibrary)>, String> {
    let startup = std::time::Instant::now();
    let needs_assets = matches!(
        request,
        Request::Menu { .. }
            | Request::Play { .. }
            | Request::Open { .. }
            | Request::Capture { .. }
            | Request::Bake { .. }
            | Request::Export { .. }
    );
    let materials = needs_assets.then(crate::assets::prepare).transpose()?;
    let Some(mut launch) = run(request)? else {
        return Ok(None);
    };
    let materials = materials.ok_or("启动渲染前未准备资源")?;
    if let Some(capture) = launch.capture.take() {
        crate::capture::render(launch, capture, materials, startup)?;
        Ok(None)
    } else {
        Ok(Some((launch, materials)))
    }
}

/// 执行工具命令，或返回窗口与离屏渲染共用的启动意图。
pub fn run(request: Request) -> Result<Option<Launch>, String> {
    match request {
        Request::Menu { .. } => Ok(Some(Launch::default())),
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
        Request::Models(path) => {
            match path {
                Some(path) => {
                    let block = crate::assets::validate_model_file(&path)?;
                    println!("glTF 模型校验通过 {} → {block}", path.display());
                }
                None => {
                    crate::world::block::validate_models(&[])?;
                    println!("内置 glTF 模型校验通过");
                }
            }
            Ok(None)
        }
        Request::Roster { output } => {
            sync_roster(output)?;
            Ok(None)
        }
        Request::Pack(action) => {
            run_pack(action)?;
            Ok(None)
        }
        Request::Maintenance(name, action) => {
            println!(
                "{}",
                maintenance::run(&name, action).map_err(|e| e.to_string())?
            );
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
        Request::Play { open, metrics, .. } | Request::Open { open, metrics, .. } => {
            let (spec, kind) = resolve_launch(&open)?;
            Ok(Some(build(&open, spec, kind, metrics)))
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
            converge,
            converge_frame,
            flight_x,
        } => {
            let (spec, kind) = resolve_launch(&open)?;
            let mut launch = build(&open, spec, kind, false);
            let capture = Capture {
                path: output,
                wait,
                time,
                size: resolution,
                camera,
                post,
                converge,
                converge_frame,
                flight_x,
            };
            launch.capture = Some(capture);
            Ok(Some(launch))
        }
        Request::Export { open, output, step } => {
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
    if open.overrides.seed == Seed::Random {
        spec.seed = Some(random_seed()?);
    }
    Ok((spec, kind))
}

// 仅在未指定种子、存档本身也没有种子时固定。写回对象必须来自原始存档。
fn pin_missing_seed(name: &str) -> Result<u32, String> {
    let mut saved = WorldSpec::load(name)?;
    if let Some(seed) = saved.seed {
        return Ok(seed);
    }
    let seed = random_seed()?;
    saved.seed = Some(seed);
    saved.save(name, true)?;
    log::info!("世界 {name} 固定随机种子 {seed}");
    Ok(seed)
}

fn resolve_launch(open: &Open) -> Result<(WorldSpec, MapKind), String> {
    let (mut spec, kind) = resolve(open)?;
    if let Some(name) = &open.world
        && spec.seed.is_none()
    {
        spec.seed = Some(pin_missing_seed(name)?);
    }
    Ok((spec, kind))
}

fn build(open: &Open, spec: WorldSpec, kind: MapKind, metrics: bool) -> Launch {
    let biome = open.biome(&spec);
    Launch {
        entry: Entry::World,
        map: kind,
        seed: spec.seed,
        height: spec.height,
        biome,
        metrics,
        world: open.world.clone(),
        capture: None,
    }
}

fn create(edit: Edit) -> Result<(), String> {
    let mut spec = WorldSpec::default();
    edit.overrides.apply(&mut spec);
    spec.map_kind()?;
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

fn terrain_config(
    seed: u32,
    height: usize,
    biome: BiomeOverride,
) -> crate::world::terrain::TerrainConfig {
    let mut terrain = crate::config::terrain(seed).with_height(height);
    match biome {
        BiomeOverride::Default => {}
        BiomeOverride::Clear => terrain = terrain.with_biome(None),
        BiomeOverride::Force(biome) => terrain = terrain.with_biome(Some(biome)),
    }
    terrain
}

fn random_seed() -> Result<u32, String> {
    getrandom::u32().map_err(|err| format!("无法获取随机种子: {err}"))
}

/// 按游戏内流式加载的精度分层预生成地形，写进 `worlds/<名字>/regions/`。
fn bake(open: Open, detail: Option<i32>, distance: Option<i32>) -> Result<(), String> {
    use std::time::Instant;

    let name = required_name(open.world.clone(), "bake")?;
    let (spec, kind) = resolve(&open)?;
    if kind.scene().is_some() {
        return Err(format!(
            "{name} 使用固定地图 {}，场景数据已经在 assets/scenes，不需要预生成",
            kind.name()
        ));
    }
    let settings = crate::config::load_settings(crate::config::SETTINGS_FILE.as_ref());
    let detail = detail.unwrap_or(settings.detail);
    let distance = distance.unwrap_or(settings.distance);
    if detail < 1 || distance <= detail || distance > 256 {
        return Err(format!(
            "预生成范围无效：detail={detail}, distance={distance}（需要 1 ≤ detail < distance ≤ 256）"
        ));
    }
    let seed = match spec.seed {
        Some(seed) => seed,
        None => pin_missing_seed(&name)?,
    };
    let layout = crate::lod::LodLayout::from_chunk_radii(detail, distance);
    let biome = open.biome(&spec);
    let terrain = terrain_config(seed, usize::from(spec.height), biome);
    let algorithm = kind.algorithm().expect("固定地图已在上方拒绝");
    let cache_key = CacheKey::from_terrain(&terrain, algorithm);
    let store = ChunkStore::open(&name, cache_key.clone())?;
    let cache = ChunkStore::dir(&name, &cache_key)?.join("regions");
    let mut world = crate::world::World::with_store(terrain, kind.clone(), store);
    let camera = crate::camera::Camera::default();
    let center = crate::world::coords::ChunkPos::from_block(
        camera.position.x as i32,
        camera.position.z as i32,
    );
    println!(
        "开始预生成 {name}：种子 {seed}，高度 {}，全细节 {detail} 区块（{} 方块），总半径 {distance} 区块（{} 方块），出生区块 ({}, {})",
        spec.height,
        layout.detail_blocks(),
        layout.distance_blocks(),
        center.x,
        center.z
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
    spec.map_kind()?;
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
    let seed = spec
        .seed
        .map_or_else(|| "random".into(), |seed| seed.to_string());
    let biome = spec
        .biome
        .map_or_else(String::new, |biome| format!(" | 群系 {}", biome.name()));
    format!("{source} | seed {seed} | 高度 {}{biome}", spec.height)
}

fn describe(name: &str, spec: &WorldSpec) -> Result<String, String> {
    let path = WorldSpec::path(name)?;
    let bytes = std::fs::metadata(&path).map_or(0, |meta| meta.len());
    let source = match &spec.map {
        Some(map) => format!("固定地图 {map}"),
        None => format!("算法 {}", spec.algorithm.name()),
    };
    let seed = spec
        .seed
        .map_or_else(|| "random".into(), |seed| seed.to_string());
    let database = WorldSpec::dir(name)?.join("world.sqlite");
    let storage = if database.is_file() {
        database.display().to_string()
    } else {
        "尚未创建".into()
    };
    let cache = if spec.map_kind()?.scene().is_some() {
        "固定地图，无需地形缓存".to_string()
    } else {
        match spec.seed {
            Some(seed) => {
                let kind = spec.map_kind()?;
                let mut terrain =
                    crate::config::terrain(seed).with_height(usize::from(spec.height));
                if spec.algorithm == Algorithm::Superflat {
                    terrain = terrain.with_biome(None);
                } else if let Some(biome) = spec.biome {
                    terrain = terrain.with_biome(Some(biome));
                }
                let algorithm = kind.algorithm().expect("非固定地图必有算法");
                let key = CacheKey::from_terrain(&terrain, algorithm);
                if ChunkStore::exists(name, &key) {
                    format!("已预生成（{}）", ChunkStore::dir(name, &key)?.display())
                } else {
                    "未预生成".to_string()
                }
            }
            None => "未预生成（还没有固定种子）".to_string(),
        }
    };
    let biome = if spec.algorithm == Algorithm::Superflat {
        "不适用（超平坦）".to_string()
    } else {
        spec.biome.map_or_else(
            || "按气候分布".to_string(),
            |biome| biome.name().to_string(),
        )
    };
    Ok(format!(
        "世界 {name}\n  文件: {}（{bytes} 字节，二进制）\n  生成: {source}\n  种子: {seed}\n  高度: {}\n  群系: {biome}\n  体素与进度: {storage}\n  预生成缓存: {cache}\n",
        path.display(),
        spec.height,
    ))
}

fn print_worlds() {
    let names = WorldSpec::names();
    if names.is_empty() {
        println!("还没有世界。用 minecraft new <名字> 创建，例如：");
        println!("  minecraft new lab --algorithm superflat --height 512");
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
    println!("\n固定地图由 tools/scenes 下的脚本生成，格式见 docs/guide/assets.md。");
}

fn sync_roster(output: Option<PathBuf>) -> Result<(), String> {
    let path = output.unwrap_or_else(crate::texture::roster::default_path);
    let ids: Vec<&str> = crate::world::block::material_names().collect();
    let report = crate::texture::roster::sync(&path, &ids)?;
    println!(
        "已同步 {} 个非空气模型状态（含专用渲染状态）",
        crate::world::block::StateId::roster().count()
    );
    let action = if report.created {
        "已新建方块材质名单"
    } else if report.added.is_empty() {
        "方块材质名单已是最新"
    } else {
        "已同步方块材质名单"
    };
    println!(
        "{action}: {}（v2 资源包，共 {} 个方块，已配对 {} 个，本次新增 {} 个）",
        report.path.display(),
        report.total,
        report.bound,
        report.added.len()
    );
    if !report.added.is_empty() {
        println!("  新增方块: {}", report.added.join(", "));
    }
    if !report.preserved_unknown.is_empty() {
        println!(
            "  保留未注册条目（未删改）: {}",
            report.preserved_unknown.join(", ")
        );
    }
    Ok(())
}

#[cfg(feature = "rerun")]
fn export(open: Open, output: Option<PathBuf>, step: Option<usize>) -> Result<(), String> {
    use crate::world::viz::{self, VizOutput};
    use std::time::Instant;

    let (spec, kind) = resolve(&open)?;
    let seed = match spec.seed {
        Some(seed) => seed,
        None => getrandom::u32().map_err(|err| format!("无法获取随机地图种子: {err}"))?,
    };

    let started = Instant::now();
    let biome = open.biome(&spec);
    let terrain = terrain_config(seed, usize::from(spec.height), biome);
    let world = viz::export_region(terrain, kind);
    let generation_ms = started.elapsed().as_secs_f64() * 1000.0;

    let viz_output = match &output {
        Some(path) => VizOutput::Save(path.clone()),
        None => VizOutput::Spawn,
    };
    viz::log_region(&world, seed, viz_output, step, generation_ms)
        .map_err(|err| format!("Rerun 导出失败: {err}"))?;

    let target = match &output {
        Some(path) => path.display().to_string(),
        None => "Rerun Viewer".to_string(),
    };
    let mesh = step.unwrap_or(1).next_power_of_two();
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

fn parse_pack_command(rest: &[OsString]) -> Result<Request, String> {
    let usage = "请使用 minecraft pack <import|list|check|export|export-model> ...（详见 minecraft help pack）";
    let Some((sub, tail)) = rest.split_first() else {
        return Err(usage.into());
    };
    let Some(sub) = sub.to_str() else {
        return Err(usage.into());
    };
    let plain_path = |arg: &OsString, label: &str| -> Result<PathBuf, String> {
        let s = arg.to_string_lossy();
        if s.is_empty() || s.starts_with('-') {
            return Err(format!("pack {sub} 缺少有效的{label}"));
        }
        Ok(PathBuf::from(arg))
    };
    let sqlite_pack = |arg: &OsString| -> Result<PathBuf, String> {
        let path = plain_path(arg, "资源包路径（.sqlite）")?;
        if path.extension().and_then(|s| s.to_str()) != Some("sqlite") {
            return Err(format!(
                "{}: 资源包文件必须使用 .sqlite 后缀",
                path.display()
            ));
        }
        Ok(path)
    };
    let action = match sub {
        "list" => match tail {
            [pack] => PackAction::List {
                pack: sqlite_pack(pack)?,
            },
            _ => return Err("请使用 minecraft pack list <包.sqlite>".into()),
        },
        "check" => match tail {
            [flag] if flag == "--embedded" => PackAction::CheckEmbedded,
            [flag, packs @ ..] if flag == "--combine" && !packs.is_empty() => {
                let packs = packs
                    .iter()
                    .map(sqlite_pack)
                    .collect::<Result<Vec<_>, _>>()?;
                PackAction::CheckCombined { packs }
            }
            [pack] => PackAction::Check {
                pack: sqlite_pack(pack)?,
            },
            _ => {
                return Err(
                    "请使用 minecraft pack check <包.sqlite>、minecraft pack check --combine <包1.sqlite> [<包2.sqlite> ...] 或 minecraft pack check --embedded"
                        .into(),
                );
            }
        },
        "import" => match tail {
            [pack, source] => PackAction::Import {
                pack: sqlite_pack(pack)?,
                source: plain_path(source, "源目录")?,
                logical_path: None,
            },
            [pack, source, flag, logical] if flag == "--as" => {
                let logical = logical
                    .to_str()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("pack import --as 需要有效的 UTF-8 逻辑路径")?;
                PackAction::Import {
                    pack: sqlite_pack(pack)?,
                    source: plain_path(source, "源文件")?,
                    logical_path: Some(logical.to_owned()),
                }
            }
            _ => {
                return Err(
                    "请使用 minecraft pack import <包.sqlite> <源目录> 或 <源文件> --as <逻辑路径>"
                        .into(),
                );
            }
        },
        "export" => match tail {
            [pack, out] => PackAction::Export {
                pack: sqlite_pack(pack)?,
                output_dir: plain_path(out, "输出目录")?,
                logical_path: None,
            },
            [pack, out, flag, logical] if flag == "--path" => {
                let logical = logical
                    .to_str()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("pack export --path 需要有效的 UTF-8 逻辑路径")?;
                PackAction::Export {
                    pack: sqlite_pack(pack)?,
                    output_dir: plain_path(out, "输出目录")?,
                    logical_path: Some(logical.to_owned()),
                }
            }
            _ => {
                return Err(
                    "请使用 minecraft pack export <包.sqlite> <输出目录> [--path <逻辑路径>]"
                        .into(),
                );
            }
        },
        "export-model" => match tail {
            [out, model, packs @ ..] if !packs.is_empty() => {
                let model = model
                    .to_str()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("pack export-model 需要有效的 UTF-8 模型逻辑路径")?;
                PackAction::ExportModel {
                    output_dir: plain_path(out, "输出目录")?,
                    model: model.to_owned(),
                    packs: packs
                        .iter()
                        .map(sqlite_pack)
                        .collect::<Result<Vec<_>, _>>()?,
                }
            }
            _ => {
                return Err(
                    "请使用 minecraft pack export-model <输出目录> <models/blocks/方块.glb> <底包.sqlite> [<覆盖包.sqlite> ...]"
                        .into(),
                );
            }
        },
        _ => return Err(usage.into()),
    };
    Ok(Request::Pack(action))
}

fn run_pack(action: PackAction) -> Result<(), String> {
    use crate::assets::pack;
    match action {
        PackAction::Import {
            pack: pack_path,
            source,
            logical_path,
        } => {
            let entries = pack::import_from_disk(&pack_path, &source, logical_path.as_deref())?;
            let total: usize = entries.iter().map(|e| e.size).sum();
            println!(
                "已导入 {} 个原件（{} 字节）→ {}",
                entries.len(),
                total,
                pack_path.display()
            );
            for entry in entries {
                println!("  {} ({} B)", entry.name, entry.size);
            }
        }
        PackAction::List { pack: pack_path } => {
            let entries = pack::list_entries(&pack_path)?;
            let total: usize = entries.iter().map(|e| e.size).sum();
            println!(
                "{}: {} 个原件，共 {} 字节",
                pack_path.display(),
                entries.len(),
                total
            );
            for entry in entries {
                println!("  {} ({} B)", entry.name, entry.size);
            }
        }
        PackAction::Check { pack: pack_path } => {
            let entries = pack::check_pack(&pack_path)?;
            let total: usize = entries.iter().map(|e| e.size).sum();
            println!(
                "v2 资源包结构校验通过 {}: {} 个原件，共 {} 字节",
                pack_path.display(),
                entries.len(),
                total
            );
        }
        PackAction::CheckCombined { packs } => {
            let compiled = crate::assets::compile_packs(&packs, crate::assets::Selection::Strict)?;
            let report = compiled.materials.report();
            let stats = compiled.stats;
            println!(
                "v2 组合校验通过（{} 个资源包）：模型覆盖 [{}]，绑定面 {}/{}，解码材质 {} 套（读取 {} 个贴图 / {} B），生成 {} 层 × {}px",
                packs.len(),
                compiled.overrides.join(", "),
                report.bound_faces,
                report.total_faces,
                stats.materials_decoded,
                stats.files_read,
                stats.bytes_read,
                report.layers,
                report.tile_size
            );
        }
        PackAction::CheckEmbedded => {
            let compiled = crate::assets::compile_embedded_strict()?;
            for &(name, bytes) in crate::assets::embedded_scenes() {
                crate::world::scene::Scene::from_bytes(bytes)
                    .map_err(|e| format!("embedded://assets/scenes/{name}.scene: {e}"))?;
            }
            let report = compiled.materials.report();
            let stats = compiled.stats;
            println!(
                "v2 内嵌资源校验通过（{} 个资源包，{} 个固定场景）：模型覆盖 [{}]，绑定面 {}/{}，解码材质 {} 套（读取 {} 个贴图 / {} B），生成 {} 层 × {}px",
                crate::assets::embedded_pack_count(),
                crate::assets::embedded_scenes().len(),
                compiled.overrides.join(", "),
                report.bound_faces,
                report.total_faces,
                stats.materials_decoded,
                stats.files_read,
                stats.bytes_read,
                report.layers,
                report.tile_size
            );
        }
        PackAction::ExportModel {
            output_dir,
            model,
            packs,
        } => {
            let entries = pack::export_model_with_deps(&packs, &model, &output_dir)?;
            let total: usize = entries.iter().map(|e| e.size).sum();
            println!(
                "已导出模型及依赖 {} 个原件（{} 字节）→ {}",
                entries.len(),
                total,
                output_dir.display()
            );
            for entry in entries {
                println!("  {} ({} B)", entry.name, entry.size);
            }
        }
        PackAction::Export {
            pack: pack_path,
            output_dir,
            logical_path,
        } => {
            let entries = pack::export_originals(&pack_path, &output_dir, logical_path.as_deref())?;
            let total: usize = entries.iter().map(|e| e.size).sum();
            println!(
                "已导出 {} 个原件（{} 字节）→ {}",
                entries.len(),
                total,
                output_dir.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
