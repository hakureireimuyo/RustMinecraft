use std::path::PathBuf;

use crate::experiments::{self, ExperimentConfig};
use crate::space::{CommonOptions, SpaceKind};

#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub common: CommonOptions,
    pub experiment: ExperimentConfig,
}

impl Invocation {
    pub fn kind(&self) -> SpaceKind {
        self.experiment.kind()
    }

    pub fn output_path(&self) -> PathBuf {
        self.common
            .output
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("captures/lab/{}.png", self.kind().name())))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Help,
    List,
    Capture(Invocation),
    View(Invocation),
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
            "未知命令 `{other}`；可用命令：help、list、capture <experiment>、view <experiment>"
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
    let Some((name, flags)) = args.split_first() else {
        return Err("缺少实验名；请用 list 查看可用实验".into());
    };
    let kind = name.parse::<SpaceKind>()?;
    let mut common = CommonOptions {
        width: 1280,
        height: 720,
        output: None,
    };
    let mut experiment_args = Vec::new();
    let mut index = 0;
    while index < flags.len() {
        let flag = flags[index].as_str();
        match flag {
            "--width" | "--height" | "--output" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| format!("选项 `{flag}` 缺少值"))?;
                match flag {
                    "--width" => common.width = parse_dimension(flag, value)?,
                    "--height" => common.height = parse_dimension(flag, value)?,
                    "--output" if capture => common.output = Some(PathBuf::from(value)),
                    "--output" => {
                        return Err("view 不接受 --output；固定截图请使用 capture".into());
                    }
                    _ => unreachable!(),
                }
                index += 2;
            }
            _ => {
                experiment_args.push(flags[index].clone());
                index += 1;
            }
        }
    }
    let experiment = experiments::parse(kind, &experiment_args)?;
    Ok(Invocation { common, experiment })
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

pub fn overview() -> String {
    let mut help = String::from(
        "space-lab：用最小假设快速验证表现算法；不加载游戏世界、时间、群系或天气。

用法：
  space-lab list
  space-lab capture <experiment> [公共选项] [实验选项]
  space-lab view <experiment> [公共选项] [实验选项]
  space-lab help

公共选项：
  --width <px> --height <px>       输出/窗口尺寸（默认 1280x720）
  --output <png>                   仅 capture：输出路径（默认 captures/lab/<experiment>.png）

实验选项由各实验独立定义：
",
    );
    for kind in SpaceKind::ALL {
        help.push_str(kind.help());
        help.push('\n');
    }
    help.push_str("\nview 控制：直接移动鼠标转向，滚轮缩放，R 复位相机，Esc 退出。");
    help
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_capture_paths_follow_the_registry() {
        for &kind in SpaceKind::ALL {
            let Command::Capture(invocation) = parse(["capture", kind.name()]).unwrap() else {
                panic!("expected capture");
            };
            assert_eq!(invocation.kind(), kind);
            assert_eq!(
                invocation.output_path(),
                PathBuf::from(format!("captures/lab/{kind}.png"))
            );
            assert_eq!(
                (invocation.common.width, invocation.common.height),
                (1280, 720)
            );
            assert!(overview().contains(kind.help()));
            assert!(parse(["view", kind.name(), "--output", "no.png"]).is_err());
            assert!(parse(["capture", kind.name(), "--width", "0"]).is_err());
            assert!(parse(["capture", kind.name(), "--unknown", "1"]).is_err());
            assert!(parse(["capture", kind.name(), "--missing"]).is_err());
        }
        assert!(parse(["capture", "unknown"]).is_err());
    }
}
