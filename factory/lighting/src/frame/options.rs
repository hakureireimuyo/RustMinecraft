use std::path::PathBuf;

use super::fixtures::SCENES;
use lighting_core::layout::{LOCAL_LAYOUT, Layout, LocalLayout, SUN_LAYOUT};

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

pub(crate) const LIGHTMAP_CHANNELS: [&str; 8] = [
    "final",
    "ambient",
    "direct",
    "local",
    "shadow",
    "sky-level",
    "block-level",
    "ao",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Native,
    Lightmap,
    Display,
    Reference,
    Mellow,
}

impl Look {
    pub fn lightmap(self) -> bool {
        matches!(self, Self::Lightmap | Self::Reference)
    }

    pub fn display(self) -> bool {
        matches!(self, Self::Display | Self::Reference | Self::Mellow)
    }

    pub fn channels(self) -> &'static [&'static str] {
        if self.lightmap() {
            &LIGHTMAP_CHANNELS
        } else {
            &CHANNELS
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Lightmap => "lightmap",
            Self::Display => "display",
            Self::Reference => "reference",
            Self::Mellow => "mellow",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Capture,
    Inspect,
    Bench,
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Analysis {
    Standard,
    Audit,
    Path(&'static [u32]),
}

impl Analysis {
    pub const EDGES: &[u32] = &[2, 4, 8];

    fn args(self) -> &'static str {
        match self {
            Self::Standard => "",
            Self::Audit => " --precheck audit",
            Self::Path([2]) => " --path-tiles 2",
            Self::Path([4]) => " --path-tiles 4",
            Self::Path([8]) => " --path-tiles 8",
            Self::Path(_) => " --path-tiles all",
        }
    }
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
    pub look: Look,
    pub size: [u32; 2],
    pub time: f32,
    pub channel: usize,
    pub local_layout: LocalLayout,
    pub word_cache: bool,
    pub visibility_cache: bool,
    pub compare_words: bool,
    pub sun_layout: Layout,
    pub local: LocalMode,
    pub analysis: Analysis,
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
            look: Look::Native,
            size: [640, 360],
            time: if matches!(scene, "courtyard" | "walls") {
                64800.
            } else if scene == "ridge" {
                458.
            } else {
                14400.
            },
            channel: 0,
            local_layout: LOCAL_LAYOUT,
            word_cache: false,
            visibility_cache: false,
            compare_words: false,
            sun_layout: SUN_LAYOUT,
            local: LocalMode::Full,
            analysis: Analysis::Standard,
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
        let mut channel = "final";
        let mut explicit_words = false;
        let mut volume_flag = None;
        for pair in args.chunks(2) {
            let [flag, value] = pair else {
                return Err(format!("{} 缺少参数", pair[0]));
            };
            if matches!(
                flag.as_str(),
                "--local-layout" | "--sun-layout" | "--word-cache" | "--visibility-cache"
            ) {
                volume_flag = Some(flag);
            }
            match flag.as_str() {
                "--look" if matches!(cmd, Command::Capture | Command::View) => {
                    opts.look = match value.as_str() {
                        "native" => Look::Native,
                        "lightmap" => Look::Lightmap,
                        "display" => Look::Display,
                        "reference" => Look::Reference,
                        "mellow" => Look::Mellow,
                        _ => {
                            return Err(
                                "--look 需要 native、lightmap、display、reference 或 mellow".into(),
                            );
                        }
                    };
                }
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
                            .filter(|n| (0.0..=nature_core::DAY_CYCLE_SECONDS).contains(n))
                            .ok_or("--time 需要 0..86400 的秒数")?,
                    );
                }
                "--channel" if matches!(cmd, Command::Capture | Command::View) => {
                    channel = value;
                }
                "--local-layout" => {
                    explicit_words = true;
                    opts.local_layout = match value.as_str() {
                        "cube" => LocalLayout::Cube,
                        _ => LocalLayout::Column(layout(value).map_err(|e| format!("{e}, cube"))?),
                    };
                }
                "--word-cache" | "--visibility-cache" => {
                    let on = match value.as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err(format!("{flag} 需要 on 或 off")),
                    };
                    if flag == "--word-cache" {
                        explicit_words = true;
                        opts.word_cache = on;
                    } else {
                        opts.visibility_cache = on;
                    }
                }
                "--compare" if matches!(cmd, Command::Inspect | Command::Bench) => {
                    if value != "words" || opts.compare_words {
                        return Err("仅支持一次 --compare words".into());
                    }
                    opts.compare_words = true;
                }
                "--sun-layout" => opts.sun_layout = layout(value)?,
                "--precheck" | "--path-tiles" => {
                    if cmd != Command::Inspect || opts.analysis != Analysis::Standard {
                        return Err("仅 lighting inspect 可选一次 --precheck audit 或 --path-tiles 2|4|8|all".into());
                    }
                    opts.analysis = match (flag.as_str(), value.as_str()) {
                        ("--precheck", "audit") => Analysis::Audit,
                        ("--precheck", _) => return Err("--precheck 仅支持 audit".into()),
                        (_, "2") => Analysis::Path(&[2]),
                        (_, "4") => Analysis::Path(&[4]),
                        (_, "8") => Analysis::Path(&[8]),
                        (_, "all") => Analysis::Path(Analysis::EDGES),
                        _ => return Err("--path-tiles 需要 2、4、8 或 all".into()),
                    };
                }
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
                            "此光照命令不能关闭 `{value}`，请运行 lighting help"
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
        let channels = opts.look.channels();
        opts.channel = channels
            .iter()
            .position(|&name| name == channel)
            .ok_or_else(|| {
                format!(
                    "{} 未知通道 {channel}，可选：{}",
                    opts.look.name(),
                    channels.join(", ")
                )
            })?;
        if opts.look.lightmap() {
            if let Some(flag) = volume_flag {
                return Err(format!(
                    "光照图使用顶点光级，请移除 {flag} 或改用 --look native"
                ));
            }
            if !opts.sun_filter
                || matches!(opts.local, LocalMode::OpaqueOnly | LocalMode::Unoccluded)
            {
                return Err("光照图使用静态阴影，只可关闭 local、shadow 或 post".into());
            }
        }
        if opts.analysis != Analysis::Standard && opts.local != LocalMode::Full {
            return Err("遮挡诊断需要完整局部光作为参照，请移除 --without local、local-filter 或 local-occlusion".into());
        }
        if opts.visibility_cache && (opts.compare_words || opts.analysis != Analysis::Standard) {
            return Err(
                "静态可见性缓存会跳过射线，不能与 --compare words、--precheck 或 --path-tiles 混用"
                    .into(),
            );
        }
        if opts.compare_words
            && (explicit_words
                || opts.analysis != Analysis::Standard
                || opts.local != LocalMode::Full)
        {
            return Err("--compare words 固定四组完整局部光，不与 --local-layout、--word-cache、--precheck、--path-tiles 或局部光消融混用".into());
        }
        opts.time = time.unwrap_or_else(|| Self::preset(opts.scene).time);
        Ok(opts)
    }

    pub fn with_words(&self, local_layout: LocalLayout, word_cache: bool) -> Self {
        Self {
            local_layout,
            word_cache,
            compare_words: false,
            ..self.clone()
        }
    }

    pub fn word_args(&self) -> String {
        let layout = match self.local_layout {
            LocalLayout::Column(layout) => layout_name(layout),
            LocalLayout::Cube => "cube",
        };
        let cache = if self.word_cache { "on" } else { "off" };
        format!("--local-layout {layout} --word-cache {cache}")
    }

    pub fn replay(&self) -> String {
        let mut args = format!(
            "--scene {} --time {} --width {} --height {}",
            self.scene, self.time, self.size[0], self.size[1]
        );
        if self.look != Look::Native {
            args.push_str(&format!(" --look {}", self.look.name()));
        }
        if !self.look.lightmap() {
            args.push_str(&format!(" --sun-layout {}", layout_name(self.sun_layout)));
            if self.compare_words {
                args.push_str(" --compare words");
            } else {
                args.push(' ');
                args.push_str(&self.word_args());
            }
            if self.visibility_cache {
                args.push_str(" --visibility-cache on");
            }
        }
        if let Some(name) = self.local.without() {
            args.push_str(&format!(" --without {name}"));
        }
        args.push_str(self.analysis.args());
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

fn layout_name(layout: Layout) -> &'static str {
    match layout {
        Layout::Linear => "linear",
        Layout::Brick => "brick",
        Layout::Morton => "morton",
    }
}

fn layout(name: &str) -> Result<Layout, String> {
    Layout::ALL
        .into_iter()
        .find(|&l| layout_name(l) == name)
        .ok_or_else(|| format!("未知光照布局 {name}，可选：linear, brick, morton"))
}
