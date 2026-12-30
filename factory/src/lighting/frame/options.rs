use std::path::PathBuf;

use super::super::core::layout::{LOCAL_LAYOUT, Layout, SUN_LAYOUT};
use super::fixtures::SCENES;

// The first seven indices select a surface output in frame.wgsl. Heatmaps use metrics.wgsl.
pub(crate) const CHANNELS: [&str; 10] = [
    "final",
    "ambient",
    "direct",
    "local",
    "shadow",
    "transmission",
    "emission",
    "candidates",
    "dda",
    "voxel-reads",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Capture,
    Inspect,
    Bench,
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LocalMode {
    Full,
    OpaqueOnly,
    Unoccluded,
    Off,
}

impl LocalMode {
    pub fn next(self) -> Self {
        match self {
            Self::Full => Self::OpaqueOnly,
            Self::OpaqueOnly => Self::Unoccluded,
            Self::Unoccluded => Self::Off,
            Self::Off => Self::Full,
        }
    }

    fn without(self) -> Option<&'static str> {
        match self {
            Self::Full => None,
            Self::OpaqueOnly => Some("local-filter"),
            Self::Unoccluded => Some("local-occlusion"),
            Self::Off => Some("local"),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Options {
    pub scene: &'static str,
    pub size: [u32; 2],
    pub time: f32,
    pub channel: usize,
    pub local_layout: Layout,
    pub sun_layout: Layout,
    pub local: LocalMode,
    pub shadows: bool,
    pub sun_filter: bool,
    pub post: bool,
    pub refresh: bool,
    pub samples: u32,
    pub output: Option<PathBuf>,
}

impl Options {
    pub fn preset(scene: &'static str) -> Self {
        Self {
            scene,
            size: [640, 360],
            time: if matches!(scene, "courtyard" | "walls") {
                64800.
            } else {
                14400.
            },
            channel: 0,
            local_layout: LOCAL_LAYOUT,
            sun_layout: SUN_LAYOUT,
            local: LocalMode::Full,
            shadows: true,
            sun_filter: true,
            post: true,
            refresh: false,
            samples: 15,
            output: None,
        }
    }

    pub fn parse(cmd: Command, args: &[String]) -> Result<Self, String> {
        let mut opts = Self::preset("atrium");
        let mut time = None;
        for pair in args.chunks(2) {
            let [flag, value] = pair else {
                return Err(format!("{} 缺少参数", pair[0]));
            };
            match flag.as_str() {
                "--scene" => {
                    opts.scene = SCENES.into_iter().find(|&s| s == value).ok_or_else(|| {
                        format!("未知三维场景 {value}，可选：{}", SCENES.join(", "))
                    })?;
                }
                "--width" | "--height" => {
                    opts.size[usize::from(flag == "--height")] = value
                        .parse()
                        .ok()
                        .filter(|n| (16..=4096).contains(n))
                        .ok_or_else(|| format!("{flag} 需要 16..4096 像素"))?;
                }
                "--time" => {
                    time = Some(
                        value
                            .parse::<f32>()
                            .ok()
                            .filter(|n| (0.0..=mc_nature::DAY_CYCLE_SECONDS).contains(n))
                            .ok_or("--time 需要 0..86400 的秒数")?,
                    );
                }
                "--channel" if matches!(cmd, Command::Capture | Command::View) => {
                    opts.channel = CHANNELS.iter().position(|s| s == value).ok_or_else(|| {
                        format!("未知光照通道 {value}，可选：{}", CHANNELS.join(", "))
                    })?;
                }
                "--local-layout" => opts.local_layout = layout(value)?,
                "--sun-layout" => opts.sun_layout = layout(value)?,
                "--without" => match value.as_str() {
                    "shadow" => opts.shadows = false,
                    "sun-filter" => opts.sun_filter = false,
                    "local" | "local-occlusion" | "local-filter" => {
                        let mode = match value.as_str() {
                            "local" => LocalMode::Off,
                            "local-occlusion" => LocalMode::Unoccluded,
                            _ => LocalMode::OpaqueOnly,
                        };
                        if opts.local != LocalMode::Full && opts.local != mode {
                            return Err(
                                "--without 的 local、local-occlusion、local-filter 只能选一个"
                                    .into(),
                            );
                        }
                        opts.local = mode;
                    }
                    "post" if cmd != Command::Inspect => opts.post = false,
                    _ => {
                        return Err(format!(
                            "此光照命令不能关闭 `{value}`，请运行 mc-factory help"
                        ));
                    }
                },
                "--refresh" if cmd == Command::Bench => {
                    opts.refresh = match value.as_str() {
                        "cached" => false,
                        "every" => true,
                        _ => return Err("--refresh 需要 cached 或 every".into()),
                    }
                }
                "--samples" if cmd == Command::Bench => {
                    opts.samples = value
                        .parse()
                        .ok()
                        .filter(|n| (1..=100).contains(n))
                        .ok_or("--samples 需要 1..100 的整数")?;
                }
                "--output" if cmd == Command::Capture => opts.output = Some(value.into()),
                _ => return Err(format!("三维光照命令不接受 `{flag}`，射线诊断请用 --case")),
            }
        }
        opts.time = time.unwrap_or_else(|| Self::preset(opts.scene).time);
        Ok(opts)
    }

    pub fn replay(&self) -> String {
        let mut args = format!(
            "--scene {} --time {} --width {} --height {} --local-layout {} --sun-layout {}",
            self.scene,
            self.time,
            self.size[0],
            self.size[1],
            self.local_layout.name(),
            self.sun_layout.name()
        );
        if let Some(name) = self.local.without() {
            args.push_str(&format!(" --without {name}"));
        }
        for (on, name) in [
            (self.shadows, "shadow"),
            (self.sun_filter, "sun-filter"),
            (self.post, "post"),
        ] {
            if !on {
                args.push_str(&format!(" --without {name}"));
            }
        }
        args
    }
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Brick => "brick",
            Self::Morton => "morton",
        }
    }
}

fn layout(name: &str) -> Result<Layout, String> {
    Layout::ALL
        .into_iter()
        .find(|l| l.name() == name)
        .ok_or_else(|| format!("未知光照布局 {name}，可选：linear, brick, morton"))
}
