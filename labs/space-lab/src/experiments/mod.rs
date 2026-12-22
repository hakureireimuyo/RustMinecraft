mod arguments;
pub mod block_cloud;
pub mod far_cloud;
pub mod skybox;
pub mod terrain;

use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space};
use std::{fmt, str::FromStr};

// Keep the parsed config typed and make the CLI and factory exhaustive by construction.
macro_rules! register {
    ($($module:ident => $kind:ident($config:ident)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum SpaceKind { $($kind),+ }

        #[derive(Clone, Debug, PartialEq)]
        pub enum ExperimentConfig { $($kind($module::$config)),+ }

        impl SpaceKind {
            pub const ALL: &'static [Self] = &[$(Self::$kind),+];

            pub const fn name(self) -> &'static str {
                match self { $(Self::$kind => $module::NAME),+ }
            }

            pub const fn description(self) -> &'static str {
                match self { $(Self::$kind => $module::DESCRIPTION),+ }
            }

            pub fn help(self) -> &'static str {
                match self { $(Self::$kind => $module::HELP),+ }
            }
        }

        pub fn parse(kind: SpaceKind, args: &[String]) -> Result<ExperimentConfig, String> {
            match kind {
                $(SpaceKind::$kind => $module::$config::parse(args).map(ExperimentConfig::$kind)),+
            }
        }

        impl ExperimentConfig {
            pub fn kind(&self) -> SpaceKind {
                match self { $(Self::$kind(_) => SpaceKind::$kind),+ }
            }

            pub fn create(&self, gpu: &Gpu, format: wgpu::TextureFormat, common: &CommonOptions)
                -> Result<Box<dyn Space>, String>
            {
                match self { $(Self::$kind(config) => config.create(gpu, format, common)),+ }
            }
        }
    };
}

register! {
    block_cloud => BlockCloud(BlockCloudConfig),
    skybox => Skybox(SkyboxConfig),
    far_cloud => FarCloud(FarCloudConfig),
    terrain => Terrain(TerrainConfig),
}

impl fmt::Display for SpaceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for SpaceKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.name().eq_ignore_ascii_case(value))
            .ok_or_else(|| {
                let names: Vec<_> = Self::ALL.iter().copied().map(Self::name).collect();
                format!("未知实验 `{value}`；可用实验：{}", names.join("、"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_names_parse_without_changing_the_registry() {
        for &kind in SpaceKind::ALL {
            let config = parse(kind, &[]).unwrap();
            assert_eq!(config.kind(), kind);
            assert!(kind.help().contains(kind.name()));
            assert_eq!(kind.name().parse::<SpaceKind>().unwrap(), kind);
        }
        assert!("missing".parse::<SpaceKind>().is_err());
    }
}
