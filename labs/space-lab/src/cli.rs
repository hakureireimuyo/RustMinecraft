use std::path::PathBuf;

use mc_terrain::terrain::Biome;
use mc_terrain::units::valid_world_height;

use crate::space::SpaceKind;

#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub kind: SpaceKind,
    pub options: LabOptions,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Help,
    List,
    Capture(Invocation),
    View(Invocation),
}

/// Inputs for one run. `None` means the selected space chooses its own deterministic default.
#[derive(Clone, Debug, PartialEq)]
pub struct LabOptions {
    pub width: u32,
    pub height: u32,
    pub output: Option<PathBuf>,
    pub seed: Option<u32>,
    pub time_seconds: Option<f32>,
    pub size_multiplier: Option<u32>,
    pub generation_step: Option<u8>,
    pub world_height: Option<usize>,
    pub biome: Option<Option<Biome>>,
    pub persistence: Option<f32>,
    pub wobble: Option<bool>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub distance: Option<f32>,
    pub fov: Option<f32>,
    pub target: Option<[f32; 3]>,
}

impl Default for LabOptions {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            output: None,
            seed: None,
            time_seconds: None,
            size_multiplier: None,
            generation_step: None,
            world_height: None,
            biome: None,
            persistence: None,
            wobble: None,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl Invocation {
    pub fn output_path(&self) -> PathBuf {
        self.options
            .output
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("captures/lab/{}.png", self.kind.name())))
    }
}

pub fn parse<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args
        .into_iter()
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let Some((command, rest)) = args.split_first() else {
        return Ok(Command::Help);
    };
    match command.as_str() {
        "help" | "--help" | "-h" => {
            require_empty("help", rest)?;
            Ok(Command::Help)
        }
        "list" => {
            require_empty("list", rest)?;
            Ok(Command::List)
        }
        "capture" => parse_invocation(rest, true).map(Command::Capture),
        "view" => parse_invocation(rest, false).map(Command::View),
        other => Err(format!(
            "未知命令 `{other}`；可用命令：help、list、capture <space>、view <space>"
        )),
    }
}

fn require_empty(command: &str, rest: &[String]) -> Result<(), String> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "命令 `{command}` 不接受额外参数：{}",
            rest.join(" ")
        ))
    }
}

fn parse_invocation(args: &[String], capture: bool) -> Result<Invocation, String> {
    let Some((space, flags)) = args.split_first() else {
        return Err("缺少空间名；例如 capture terrain 或 view skybox".into());
    };
    let kind = space.parse::<SpaceKind>()?;
    let mut options = LabOptions::default();
    let mut index = 0;
    while index < flags.len() {
        let flag = flags[index].as_str();
        let value = flags
            .get(index + 1)
            .ok_or_else(|| format!("选项 `{flag}` 缺少值"))?;
        match flag {
            "--output" if capture => options.output = Some(PathBuf::from(value)),
            "--output" => return Err("view 不接受 --output；固定截图请使用 capture".into()),
            "--width" => options.width = parse_dimension(flag, value)?,
            "--height" => options.height = parse_dimension(flag, value)?,
            "--seed" => options.seed = Some(parse_u32(flag, value)?),
            "--time" => options.time_seconds = Some(parse_finite(flag, value)?),
            "--size" => options.size_multiplier = Some(parse_size(value)?),
            "--generation-step" => options.generation_step = Some(parse_generation_step(value)?),
            "--height-limit" | "--world-height" => {
                let height = value
                    .parse::<usize>()
                    .map_err(|_| format!("`{flag}` 需要 512、1024 或 2048，收到 `{value}`"))?;
                if !valid_world_height(height) {
                    return Err(format!("`{flag}` 需要 512、1024 或 2048，收到 `{value}`"));
                }
                options.world_height = Some(height);
            }
            "--biome" => options.biome = Some(parse_biome(value)?),
            "--persistence" => {
                let persistence = parse_finite(flag, value)?;
                if !(0.0..=1.0).contains(&persistence) {
                    return Err(format!("`--persistence` 必须在 0..=1 内，收到 `{value}`"));
                }
                options.persistence = Some(persistence);
            }
            "--wobble" => options.wobble = Some(parse_toggle(flag, value)?),
            "--yaw" => options.yaw = Some(parse_finite(flag, value)?),
            "--pitch" => options.pitch = Some(parse_finite(flag, value)?),
            "--fov" => {
                let fov = parse_finite(flag, value)?;
                if !(10.0..=140.0).contains(&fov) {
                    return Err(format!("`--fov` 必须在 10..=140 度内，收到 `{value}`"));
                }
                options.fov = Some(fov);
            }
            "--distance" => {
                let distance = parse_finite(flag, value)?;
                if distance <= 0.0 {
                    return Err(format!("`--distance` 必须大于 0，收到 `{value}`"));
                }
                options.distance = Some(distance);
            }
            "--target" => options.target = Some(parse_target(value)?),
            other => {
                return Err(format!(
                    "未知选项 `{other}`；运行 `space-lab help` 查看当前命令支持的选项"
                ));
            }
        }
        index += 2;
    }
    Ok(Invocation { kind, options })
}

fn parse_dimension(flag: &str, value: &str) -> Result<u32, String> {
    let parsed = value
        .parse::<u32>()
        .map_err(|_| format!("`{flag}` 需要 1..=8192 的整数，收到 `{value}`"))?;
    if (1..=8192).contains(&parsed) {
        Ok(parsed)
    } else {
        Err(format!("`{flag}` 需要 1..=8192，收到 `{value}`"))
    }
}

fn parse_u32(flag: &str, value: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("`{flag}` 需要 u32 整数，收到 `{value}`"))
}

fn parse_finite(flag: &str, value: &str) -> Result<f32, String> {
    let parsed = value
        .parse::<f32>()
        .map_err(|_| format!("`{flag}` 需要有限数字，收到 `{value}`"))?;
    if parsed.is_finite() {
        Ok(parsed)
    } else {
        Err(format!("`{flag}` 需要有限数字，收到 `{value}`"))
    }
}

fn parse_size(value: &str) -> Result<u32, String> {
    let multiplier = value
        .strip_suffix('x')
        .and_then(|number| number.parse::<u32>().ok())
        .ok_or_else(|| format!("`--size` 需要 1x..=8x，收到 `{value}`"))?;
    if (1..=8).contains(&multiplier) {
        Ok(multiplier)
    } else {
        Err(format!("`--size` 需要 1x..=8x，收到 `{value}`"))
    }
}

fn parse_generation_step(value: &str) -> Result<u8, String> {
    match value.parse::<u8>() {
        Ok(step @ (1 | 2 | 4 | 8)) => Ok(step),
        _ => Err(format!(
            "`--generation-step` 只能是 1、2、4 或 8，收到 `{value}`"
        )),
    }
}

fn parse_biome(value: &str) -> Result<Option<Biome>, String> {
    if value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    Biome::named(&value.to_ascii_lowercase())
        .map(Some)
        .ok_or_else(|| {
            let names: Vec<_> = Biome::ALL.into_iter().map(Biome::name).collect();
            format!("未知群系 `{value}`；可用：none、{}", names.join("、"))
        })
}

fn parse_toggle(flag: &str, value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        _ => Err(format!("`{flag}` 需要 on/off，收到 `{value}`")),
    }
}

fn parse_target(value: &str) -> Result<[f32; 3], String> {
    let parts: Vec<_> = value.split(',').collect();
    if parts.len() != 3 {
        return Err(format!(
            "`--target` 需要 x,y,z，例如 0,96,0；收到 `{value}`"
        ));
    }
    let parsed = parts
        .iter()
        .map(|part| parse_finite("--target", part.trim()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok([parsed[0], parsed[1], parsed[2]])
}

pub fn overview() -> &'static str {
    "space-lab：在独立进程里验证表现空间，不链接 minecraft 游戏运行时。

用法：
  space-lab list
  space-lab capture <space> [选项]
  space-lab view <space> [选项]
  space-lab help

空间：skybox、terrain（运行 list 查看说明）

通用选项：
  --width <px> --height <px>       输出/窗口尺寸（默认 1280x720）
  --time <秒>                      一天内秒数，用于天空与地形光照
  --yaw/--pitch <度>               相机方位与俯仰
  --distance <值> --fov <度>       相机距离与垂直视场角
  --target <x,y,z>                 相机观察点

capture 额外选项：
  --output <png>                   输出路径（默认 captures/lab/<space>.png）

terrain 选项（直接调用 mc-terrain 生成器）：
  --seed <u32> --height-limit 512|1024|2048
  --biome none|plains|desert|karst|alpine|volcanic|steppe|forest|marsh|badlands
  --persistence <0..1> --wobble on|off
  --size <1x..8x> --generation-step 1|2|4|8

示例：
  cargo run -p space-lab --locked -- list
  cargo run -p space-lab --locked -- capture terrain --seed 42 --size 1x --generation-step 4 --output captures/lab/terrain.png
  cargo run -p space-lab --locked -- view skybox --time 30600 --yaw 58 --pitch -20

view 控制：左键拖动环绕，滚轮缩放，R 复位，Esc 退出。"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_defaults_to_a_reproducible_space_name() {
        let command = parse(["capture", "terrain"]).unwrap();
        let Command::Capture(invocation) = command else {
            panic!("expected capture");
        };
        assert_eq!(invocation.kind, SpaceKind::Terrain);
        assert_eq!(
            invocation.output_path(),
            PathBuf::from("captures/lab/terrain.png")
        );
        assert_eq!(invocation.options.width, 1280);
        assert_eq!(invocation.options.height, 720);
    }

    #[test]
    fn terrain_options_map_to_generator_parameters() {
        let command = parse([
            "capture",
            "terrain",
            "--seed",
            "42",
            "--size",
            "2x",
            "--generation-step",
            "2",
            "--height-limit",
            "512",
            "--biome",
            "Alpine",
            "--persistence",
            "0.6",
            "--wobble",
            "off",
            "--output",
            "captures/lab/test.png",
        ])
        .unwrap();
        let Command::Capture(invocation) = command else {
            panic!("expected capture");
        };
        let options = invocation.options;
        assert_eq!(options.seed, Some(42));
        assert_eq!(options.size_multiplier, Some(2));
        assert_eq!(options.generation_step, Some(2));
        assert_eq!(options.world_height, Some(512));
        assert_eq!(options.biome, Some(Some(Biome::Alpine)));
        assert_eq!(options.persistence, Some(0.6));
        assert_eq!(options.wobble, Some(false));
    }

    #[test]
    fn invalid_values_and_view_output_are_rejected_before_gpu_work() {
        assert!(parse(["capture", "terrain", "--size", "99x"]).is_err());
        assert!(parse(["capture", "terrain", "--generation-step", "3"]).is_err());
        assert!(parse(["capture", "terrain", "--height-limit", "999"]).is_err());
        assert!(parse(["view", "terrain", "--output", "nope.png"]).is_err());
        assert!(parse(["capture", "unknown"]).is_err());
        assert!(parse(["capture", "terrain", "--fov", "2"]).is_err());
    }
}
