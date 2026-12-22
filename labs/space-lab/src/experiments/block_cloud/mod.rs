pub mod model;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

use super::arguments;
use crate::camera::OrbitCamera;
use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceFrame};
use model::{
    ArchetypeChoice, BASE_HEIGHT, CloudArchetype, CloudStats, CloudVertex, GRID_X, GRID_Y, GRID_Z,
    PROTOTYPE_COUNT, PrototypeMesh, build_near_scene, build_prototype_library,
};

static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(1);

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const BAND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const ATLAS_AZIMUTH_VIEWS: u32 = 16;
const ATLAS_ELEVATION_VIEWS: u32 = 2;
const ATLAS_ELEVATION_DEGS: [f32; 2] = [1.5, 6.0];
const TILE_WIDTH: u32 = 128;
const TILE_HEIGHT: u32 = 96;
const ATLAS_WIDTH: u32 = ATLAS_AZIMUTH_VIEWS * TILE_WIDTH;
const ATLAS_HEIGHT: u32 = (PROTOTYPE_COUNT as u32) * ATLAS_ELEVATION_VIEWS * TILE_HEIGHT;

const TARGET_BAND_WIDTH: u32 = 6144;
const BAND_HEIGHT: u32 = 256;
const UNIFORM_DYNAMIC_STRIDE: u64 = 256;

const NEAR_CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.20,
    g: 0.36,
    b: 0.56,
    a: 1.0,
};

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x4,
    3 => Float32x4,
];

pub(super) const NAME: &str = "block-cloud";
pub(super) const DESCRIPTION: &str =
    "风格化方块云：多尺度体素云原型、多视角切空间图集与等距远景天空带复用";
pub(super) const HELP: &str =
    "  block-cloud --seed --mode sky|near|atlas --archetype auto|cumulus|stratocumulus|tower --layer all|1|2|3|1+3 --slices 1..64 --count 1..5 --erosion 0..1 --sun-azimuth --sun-elevation --haze --warmth --exposure --yaw --pitch --distance --fov --target
    --mode sky（默认）将 6 个 4/2/1 体素云原型预烘为 16×2 多视角切空间几何图集，再按 3 层景深与 64 片分帧缓存合成 360° 等距低空带；
    --mode near 近距离观察三维体素云原型与体素 AO/自遮挡；--mode atlas 检视预生成多视角重打光图集。
    view 窗口支持 M 切换模式、N 随机种子、[ / ] 旋转太阳方位角观察分帧重烘交叉淡化。
    space-lab capture block-cloud --seed 7 --mode sky --pitch -3 --fov 18 --width 640 --height 360";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Sky,
    Near,
    Atlas,
}

impl ViewMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sky => "sky",
            Self::Near => "near",
            Self::Atlas => "atlas",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Sky => Self::Near,
            Self::Near => Self::Atlas,
            Self::Atlas => Self::Sky,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    All,
    First,
    Second,
    Third,
    WithoutMiddle,
}

impl Layer {
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::First => "1",
            Self::Second => "2",
            Self::Third => "3",
            Self::WithoutMiddle => "1+3",
        }
    }

    const fn visibility(self) -> [f32; 3] {
        match self {
            Self::All => [1.0, 1.0, 1.0],
            Self::First => [1.0, 0.0, 0.0],
            Self::Second => [0.0, 1.0, 0.0],
            Self::Third => [0.0, 0.0, 1.0],
            Self::WithoutMiddle => [1.0, 0.0, 1.0],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockCloudConfig {
    pub seed: u32,
    pub mode: ViewMode,
    pub archetype: ArchetypeChoice,
    pub layer: Layer,
    pub slices: u32,
    pub count: u32,
    pub erosion: f32,
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub haze: f32,
    pub warmth: f32,
    pub exposure: f32,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
}

impl Default for BlockCloudConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            mode: ViewMode::Sky,
            archetype: ArchetypeChoice::Auto,
            layer: Layer::All,
            slices: 64,
            count: 1,
            erosion: 0.35,
            sun_azimuth: -146.0,
            sun_elevation: 42.0,
            haze: 1.0,
            warmth: 1.0,
            exposure: 1.0,
            yaw: None,
            pitch: None,
            distance: None,
            fov: None,
            target: None,
        }
    }
}

impl BlockCloudConfig {
    pub(super) fn create(
        &self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        Ok(Box::new(BlockCloudSpace::new(gpu, format, common, self)?))
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut config = Self::default();
        for (flag, value) in arguments::pairs(args)? {
            match flag {
                "--seed" => config.seed = arguments::u32_value(flag, value)?,
                "--mode" => {
                    config.mode = match value {
                        "sky" => ViewMode::Sky,
                        "near" => ViewMode::Near,
                        "atlas" => ViewMode::Atlas,
                        _ => {
                            return Err(format!(
                                "`--mode` 收到 `{value}`；请用 sky（等距远景天空带）、near（三维原型近景）或 atlas（多视角图集检视）"
                            ));
                        }
                    }
                }
                "--archetype" => {
                    config.archetype = match value {
                        "auto" => ArchetypeChoice::Auto,
                        "cumulus" => ArchetypeChoice::Fixed(CloudArchetype::Cumulus),
                        "stratocumulus" => ArchetypeChoice::Fixed(CloudArchetype::Stratocumulus),
                        "tower" => ArchetypeChoice::Fixed(CloudArchetype::Tower),
                        _ => {
                            return Err(format!(
                                "`--archetype` 收到 `{value}`；请用 auto、cumulus、stratocumulus 或 tower"
                            ));
                        }
                    }
                }
                "--layer" => {
                    config.layer = match value {
                        "all" => Layer::All,
                        "1" => Layer::First,
                        "2" => Layer::Second,
                        "3" => Layer::Third,
                        "1+3" => Layer::WithoutMiddle,
                        _ => {
                            return Err(format!(
                                "`--layer` 收到 `{value}`；请用 1、2、3（从远到近）、1+3（去掉中层）或 all"
                            ));
                        }
                    }
                }
                "--slices" => {
                    config.slices = arguments::u32_value(flag, value)?;
                    if !(1..=64).contains(&config.slices) {
                        return Err(format!("`--slices` 需要在 1..=64 内，收到 `{value}`"));
                    }
                }
                "--count" => {
                    config.count = arguments::u32_value(flag, value)?;
                    if !(1..=5).contains(&config.count) {
                        return Err(format!("`--count` 需要在 1..=5 内，收到 `{value}`"));
                    }
                }
                "--erosion" => config.erosion = arguments::ranged_f32(flag, value, 0.0, 1.0)?,
                "--sun-azimuth" => {
                    config.sun_azimuth = arguments::ranged_f32(flag, value, -180.0, 180.0)?
                }
                "--sun-elevation" => {
                    config.sun_elevation = arguments::ranged_f32(flag, value, 3.0, 85.0)?
                }
                "--haze" => config.haze = arguments::ranged_f32(flag, value, 0.0, 1.5)?,
                "--warmth" => config.warmth = arguments::ranged_f32(flag, value, 0.0, 2.0)?,
                "--exposure" => config.exposure = arguments::ranged_f32(flag, value, 0.25, 3.0)?,
                "--yaw" => config.yaw = Some(arguments::finite(flag, value)?),
                "--pitch" => config.pitch = Some(arguments::ranged_f32(flag, value, -85.0, 85.0)?),
                "--distance" => {
                    config.distance = Some(arguments::ranged_f32(flag, value, 0.1, 10_000.0)?)
                }
                "--fov" => config.fov = Some(arguments::ranged_f32(flag, value, 10.0, 140.0)?),
                "--target" => config.target = Some(arguments::target(value)?),
                other => {
                    return Err(format!(
                        "block-cloud 不接受选项 `{other}`；可用 --mode sky|near|atlas 切换观察层级"
                    ));
                }
            }
        }
        Ok(config)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VoxelUniform {
    view_projection: [[f32; 4]; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_to_eye: [f32; 4],
    sun_and_warmth: [f32; 4],
    controls: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DistantSkyUniform {
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    view: [f32; 4],
    light: [f32; 4],
    layers: [f32; 4],
    seed: [f32; 4],
    metrics: [f32; 4],
}

struct NearMeshGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    clouds: Vec<CloudStats>,
}

struct AtlasPrototypeSlice {
    first_index: u32,
    index_count: u32,
}

struct PrototypeLibraryGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    slices: Vec<AtlasPrototypeSlice>,
    stats: Vec<CloudStats>,
}

pub struct BlockCloudSpace {
    config: BlockCloudConfig,
    target_format: wgpu::TextureFormat,
    camera: OrbitCamera,

    near_pipeline: wgpu::RenderPipeline,
    near_bind_group: wgpu::BindGroup,
    near_uniform: wgpu::Buffer,
    near_depth_view: wgpu::TextureView,
    near_mesh: NearMeshGpu,

    atlas_bake_pipeline: wgpu::RenderPipeline,
    atlas_bake_bind_group: wgpu::BindGroup,
    atlas_bake_uniforms: wgpu::Buffer,
    atlas_depth_view: wgpu::TextureView,
    atlas_geo_view: wgpu::TextureView,
    atlas_occ_view: wgpu::TextureView,
    atlas_sampler: wgpu::Sampler,
    prototypes_gpu: PrototypeLibraryGpu,

    band_width: u32,
    band_bake_pipeline: wgpu::RenderPipeline,
    band_bake_bind_group: wgpu::BindGroup,
    band_bake_uniform: wgpu::Buffer,
    // Triple-buffered equirectangular band ring: [0 = prev_complete, 1 = curr_complete, 2 = building]
    band_textures: [wgpu::Texture; 3],
    band_views: [wgpu::TextureView; 3],
    band_sampler: wgpu::Sampler,
    band_prev_idx: usize,
    band_curr_idx: usize,
    band_build_idx: usize,
    next_slice: u32,
    completed_cycles: u64,
    building_wind_deg: f32,
    building_sun_az: f32,
    building_sun_el: f32,

    sky_layout: wgpu::BindGroupLayout,
    sky_pipeline: wgpu::RenderPipeline,
    atlas_inspect_pipeline: wgpu::RenderPipeline,
    sky_uniform: wgpu::Buffer,
    sky_bind_group: wgpu::BindGroup,

    seed_vec: [f32; 4],
}

impl BlockCloudSpace {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
        config: &BlockCloudConfig,
    ) -> Result<Self, String> {
        let device = &gpu.device;
        let voxel_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-block-cloud-voxel-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("block_cloud.wgsl").into()),
        });
        let distant_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space-lab-block-cloud-distant-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("distant_sky.wgsl").into()),
        });

        let near_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-near-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let near_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-near-uniform"),
            size: std::mem::size_of::<VoxelUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let near_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-near-bg"),
            layout: &near_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: near_uniform.as_entire_binding(),
            }],
        });
        let near_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-near-pipeline-layout"),
            bind_group_layouts: &[Some(&near_layout)],
            immediate_size: 0,
        });
        let near_pipeline = create_voxel_pipeline(
            device,
            &near_pipeline_layout,
            &voxel_shader,
            "fs_near",
            &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            Some(wgpu::Face::Back),
        );

        let atlas_bake_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(
                        std::mem::size_of::<VoxelUniform>() as u64,
                    ),
                },
                count: None,
            }],
        });
        let total_tiles =
            (PROTOTYPE_COUNT as u64) * u64::from(ATLAS_AZIMUTH_VIEWS * ATLAS_ELEVATION_VIEWS);
        let atlas_bake_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-uniforms"),
            size: total_tiles * UNIFORM_DYNAMIC_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let atlas_bake_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-atlas-bake-bg"),
            layout: &atlas_bake_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &atlas_bake_uniforms,
                    offset: 0,
                    size: std::num::NonZeroU64::new(std::mem::size_of::<VoxelUniform>() as u64),
                }),
            }],
        });
        let atlas_bake_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space-lab-block-cloud-atlas-bake-pipeline-layout"),
                bind_group_layouts: &[Some(&atlas_bake_layout)],
                immediate_size: 0,
            });
        let atlas_bake_pipeline = create_voxel_pipeline(
            device,
            &atlas_bake_pipeline_layout,
            &voxel_shader,
            "fs_atlas_bake",
            &[
                Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
            ],
            Some(wgpu::Face::Back),
        );

        let atlas_geo_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-geo",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .1;
        let atlas_occ_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-occ",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .1;
        let atlas_depth_view = create_depth_view(device, ATLAS_WIDTH, ATLAS_HEIGHT);
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space-lab-block-cloud-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let max_dim = device.limits().max_texture_dimension_2d;
        let band_width = (max_dim.min(TARGET_BAND_WIDTH) / 64).max(1) * 64;
        let band_usages = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let (band0_tex, band0_view) = create_color_texture(
            device,
            "space-lab-block-cloud-band-0",
            band_width,
            BAND_HEIGHT,
            BAND_FORMAT,
            band_usages,
        );
        let (band1_tex, band1_view) = create_color_texture(
            device,
            "space-lab-block-cloud-band-1",
            band_width,
            BAND_HEIGHT,
            BAND_FORMAT,
            band_usages,
        );
        let (band2_tex, band2_view) = create_color_texture(
            device,
            "space-lab-block-cloud-band-2",
            band_width,
            BAND_HEIGHT,
            BAND_FORMAT,
            band_usages,
        );
        let band_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space-lab-block-cloud-band-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let band_bake_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-band-bake-layout"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                sampler_entry(3),
            ],
        });
        let band_bake_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-band-bake-uniform"),
            size: std::mem::size_of::<DistantSkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let band_bake_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space-lab-block-cloud-band-bake-bg"),
            layout: &band_bake_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: band_bake_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&atlas_occ_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });
        let band_bake_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space-lab-block-cloud-band-bake-pipeline-layout"),
                bind_group_layouts: &[Some(&band_bake_layout)],
                immediate_size: 0,
            });
        let band_bake_pipeline = create_fullscreen_pipeline(
            device,
            &band_bake_pipeline_layout,
            &distant_shader,
            "fs_band_bake",
            BAND_FORMAT,
        );

        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-sky-layout"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                sampler_entry(3),
                texture_entry(4),
                texture_entry(5),
                sampler_entry(6),
            ],
        });
        let sky_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-sky-uniform"),
            size: std::mem::size_of::<DistantSkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space-lab-block-cloud-sky-pipeline-layout"),
            bind_group_layouts: &[Some(&sky_layout)],
            immediate_size: 0,
        });
        let sky_pipeline = create_fullscreen_pipeline(
            device,
            &sky_pipeline_layout,
            &distant_shader,
            "fs_sky",
            format,
        );
        let atlas_inspect_pipeline = create_fullscreen_pipeline(
            device,
            &sky_pipeline_layout,
            &distant_shader,
            "fs_atlas_inspect",
            format,
        );

        let near_mesh = upload_near_mesh(
            device,
            config.seed,
            config.count,
            config.erosion,
            config.archetype,
        )?;
        let prototypes = build_prototype_library(config.seed, config.erosion, config.archetype);
        let prototypes_gpu = upload_prototype_library(device, &prototypes)?;
        let near_depth_view = create_depth_view(device, common.width, common.height);

        let band_views = [band0_view, band1_view, band2_view];
        let sky_bind_group = create_sky_bind_group(
            device,
            &sky_layout,
            &sky_uniform,
            &atlas_geo_view,
            &atlas_occ_view,
            &atlas_sampler,
            &band_views[0],
            &band_views[1],
            &band_sampler,
        );

        let camera = default_camera_for(config);
        let seed_vec = seed_uniforms(config.seed);

        let mut space = Self {
            config: config.clone(),
            target_format: format,
            camera,
            near_pipeline,
            near_bind_group,
            near_uniform,
            near_depth_view,
            near_mesh,
            atlas_bake_pipeline,
            atlas_bake_bind_group,
            atlas_bake_uniforms,
            atlas_depth_view,
            atlas_geo_view,
            atlas_occ_view,
            atlas_sampler,
            prototypes_gpu,
            band_width,
            band_bake_pipeline,
            band_bake_bind_group,
            band_bake_uniform,
            band_textures: [band0_tex, band1_tex, band2_tex],
            band_views,
            band_sampler,
            band_prev_idx: 0,
            band_curr_idx: 1,
            band_build_idx: 2,
            next_slice: 0,
            completed_cycles: 0,
            building_wind_deg: 0.0,
            building_sun_az: config.sun_azimuth,
            building_sun_el: config.sun_elevation,
            sky_layout,
            sky_pipeline,
            atlas_inspect_pipeline,
            sky_uniform,
            sky_bind_group,
            seed_vec,
        };
        space.bake_atlas_and_initial_band(gpu);
        log::info!("{}", space.summary());
        Ok(space)
    }

    fn rebuild_sky_bind_group(&mut self, device: &wgpu::Device) {
        self.sky_bind_group = create_sky_bind_group(
            device,
            &self.sky_layout,
            &self.sky_uniform,
            &self.atlas_geo_view,
            &self.atlas_occ_view,
            &self.atlas_sampler,
            &self.band_views[self.band_prev_idx],
            &self.band_views[self.band_curr_idx],
            &self.band_sampler,
        );
    }

    fn write_atlas_tile_uniforms(&self, gpu: &Gpu) {
        let total_tiles =
            PROTOTYPE_COUNT * (ATLAS_AZIMUTH_VIEWS as usize) * (ATLAS_ELEVATION_VIEWS as usize);
        let mut raw = vec![0u8; total_tiles * (UNIFORM_DYNAMIC_STRIDE as usize)];
        let center = Vec3::new(0.0, 17.5, 0.0);
        let mut tile_index = 0usize;

        for _proto in 0..PROTOTYPE_COUNT {
            for (el_idx, &el_deg) in ATLAS_ELEVATION_DEGS.iter().enumerate() {
                let _ = el_idx;
                let theta = el_deg.to_radians();
                for az_idx in 0..ATLAS_AZIMUTH_VIEWS {
                    let phi =
                        (az_idx as f32) * std::f32::consts::TAU / (ATLAS_AZIMUTH_VIEWS as f32);
                    let to_eye = Vec3::new(
                        phi.sin() * theta.cos(),
                        theta.sin(),
                        phi.cos() * theta.cos(),
                    )
                    .normalize();
                    let forward = -to_eye;
                    let right = forward.cross(Vec3::Y).normalize();
                    let up = right.cross(forward).normalize();
                    let vp = ortho_view_projection(center, right, up, forward, 35.5, 22.0, 48.0);

                    let uniform = VoxelUniform {
                        view_projection: vp.to_cols_array_2d(),
                        cam_right: right.extend(0.0).to_array(),
                        cam_up: up.extend(0.0).to_array(),
                        cam_to_eye: to_eye.extend(0.0).to_array(),
                        sun_and_warmth: [0.0, 1.0, 0.0, self.config.warmth],
                        controls: [self.config.haze, self.config.exposure, 0.0, 0.0],
                    };
                    let offset = tile_index * (UNIFORM_DYNAMIC_STRIDE as usize);
                    let bytes = bytemuck::bytes_of(&uniform);
                    raw[offset..offset + bytes.len()].copy_from_slice(bytes);
                    tile_index += 1;
                }
            }
        }
        gpu.queue.write_buffer(&self.atlas_bake_uniforms, 0, &raw);
    }

    fn distant_uniform(
        &self,
        camera: OrbitCamera,
        aspect: f32,
        crossfade: f32,
        wind_deg: f32,
        sun_az_deg: f32,
        sun_el_deg: f32,
    ) -> DistantSkyUniform {
        let (forward, right, up) = camera.basis();
        let vis = self.config.layer.visibility();
        DistantSkyUniform {
            forward: forward.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            view: [
                (camera.fov_y.to_radians() * 0.5).tan(),
                aspect,
                crossfade,
                wind_deg,
            ],
            light: [
                sun_az_deg.to_radians(),
                sun_el_deg.to_radians(),
                self.config.warmth,
                self.config.exposure,
            ],
            layers: [self.config.haze, vis[0], vis[1], vis[2]],
            seed: self.seed_vec,
            metrics: [
                self.band_width as f32,
                BAND_HEIGHT as f32,
                PROTOTYPE_COUNT as f32,
                ATLAS_AZIMUTH_VIEWS as f32,
            ],
        }
    }

    fn encode_band_slice(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        slice: u32,
        total_slices: u32,
        clear_first: bool,
    ) {
        let total = total_slices.max(1);
        let x0 = (slice * self.band_width) / total;
        let x1 = ((slice + 1) * self.band_width) / total;
        if x1 <= x0 {
            return;
        }
        let load = if clear_first {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-block-cloud-band-slice-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(
            0.0,
            0.0,
            self.band_width as f32,
            BAND_HEIGHT as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(x0, 0, x1 - x0, BAND_HEIGHT);
        pass.set_pipeline(&self.band_bake_pipeline);
        pass.set_bind_group(0, &self.band_bake_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Bakes all 192 multi-view G-buffer tiles in one pass, then populates the equirectangular
    /// horizon band through the configured `0..slices` scissored partition.
    fn bake_atlas_and_initial_band(&mut self, gpu: &Gpu) {
        self.write_atlas_tile_uniforms(gpu);
        let bake_uniform = self.distant_uniform(
            self.camera,
            16.0 / 9.0,
            1.0,
            0.0,
            self.config.sun_azimuth,
            self.config.sun_elevation,
        );
        gpu.queue.write_buffer(
            &self.band_bake_uniform,
            0,
            bytemuck::bytes_of(&bake_uniform),
        );

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("space-lab-block-cloud-prebake-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space-lab-block-cloud-atlas-bake-pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.atlas_geo_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.atlas_occ_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.atlas_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.atlas_bake_pipeline);
            pass.set_vertex_buffer(0, self.prototypes_gpu.vertices.slice(..));
            pass.set_index_buffer(
                self.prototypes_gpu.indices.slice(..),
                wgpu::IndexFormat::Uint32,
            );

            let mut tile_index = 0u32;
            for (proto_idx, proto_slice) in self.prototypes_gpu.slices.iter().enumerate() {
                for el_idx in 0..ATLAS_ELEVATION_VIEWS {
                    let row = (proto_idx as u32) * ATLAS_ELEVATION_VIEWS + el_idx;
                    for az_idx in 0..ATLAS_AZIMUTH_VIEWS {
                        pass.set_viewport(
                            (az_idx * TILE_WIDTH) as f32,
                            (row * TILE_HEIGHT) as f32,
                            TILE_WIDTH as f32,
                            TILE_HEIGHT as f32,
                            0.0,
                            1.0,
                        );
                        let dyn_offset = tile_index * (UNIFORM_DYNAMIC_STRIDE as u32);
                        pass.set_bind_group(0, &self.atlas_bake_bind_group, &[dyn_offset]);
                        pass.draw_indexed(
                            proto_slice.first_index
                                ..proto_slice.first_index + proto_slice.index_count,
                            0,
                            0..1,
                        );
                        tile_index += 1;
                    }
                }
            }
        }

        let slices = self.config.slices.max(1);
        for slice in 0..slices {
            self.encode_band_slice(
                &mut encoder,
                &self.band_views[self.band_curr_idx],
                slice,
                slices,
                slice == 0,
            );
        }
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.band_textures[self.band_curr_idx],
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &self.band_textures[self.band_prev_idx],
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: self.band_width,
                height: BAND_HEIGHT,
                depth_or_array_layers: 1,
            },
        );

        gpu.queue.submit(std::iter::once(encoder.finish()));
        self.next_slice = 0;
        self.completed_cycles = 1;
        self.building_wind_deg = 0.0;
        self.building_sun_az = self.config.sun_azimuth;
        self.building_sun_el = self.config.sun_elevation;
        self.rebuild_sky_bind_group(&gpu.device);
    }

    fn regenerate_seed(&mut self, gpu: &Gpu, new_seed: u32) -> Result<(), String> {
        self.config.seed = new_seed;
        self.seed_vec = seed_uniforms(new_seed);
        self.near_mesh = upload_near_mesh(
            &gpu.device,
            self.config.seed,
            self.config.count,
            self.config.erosion,
            self.config.archetype,
        )?;
        let prototypes =
            build_prototype_library(self.config.seed, self.config.erosion, self.config.archetype);
        self.prototypes_gpu = upload_prototype_library(&gpu.device, &prototypes)?;
        self.bake_atlas_and_initial_band(gpu);
        Ok(())
    }
}

impl Space for BlockCloudSpace {
    fn camera(&self) -> OrbitCamera {
        self.camera
    }

    fn camera_mut(&mut self) -> &mut OrbitCamera {
        &mut self.camera
    }

    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.near_depth_view = create_depth_view(&gpu.device, width, height);
    }

    fn zoom(&mut self, scroll: f64) {
        match self.config.mode {
            ViewMode::Sky => {
                self.camera.fov_y =
                    (self.camera.fov_y * ((-scroll * 0.0018) as f32).exp()).clamp(10.0, 110.0);
            }
            ViewMode::Near | ViewMode::Atlas => self.camera.zoom(scroll),
        }
    }

    fn extra_controls(&self) -> &'static str {
        " | M mode | N seed | [ ] sun"
    }

    fn key_pressed(&mut self, key: winit::keyboard::KeyCode) -> bool {
        match key {
            winit::keyboard::KeyCode::KeyM => {
                self.config.mode = self.config.mode.next();
                self.camera = default_camera_for(&self.config);
                true
            }
            winit::keyboard::KeyCode::BracketLeft => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth - 15.0);
                true
            }
            winit::keyboard::KeyCode::BracketRight => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth + 15.0);
                true
            }
            winit::keyboard::KeyCode::KeyN => {
                self.config.seed = random_seed();
                self.seed_vec = seed_uniforms(self.config.seed);
                // Defer GPU prototype rebuild to next update() where &Gpu is available.
                self.completed_cycles = 0;
                true
            }
            _ => false,
        }
    }

    fn update(&mut self, gpu: &Gpu, frame: &SpaceFrame) {
        if self.completed_cycles == 0 {
            let _ = self.regenerate_seed(gpu, self.config.seed);
        }
        // Single-shot headless capture has elapsed_seconds == 0.0 and uses the pre-baked band.
        if self.config.mode != ViewMode::Sky || frame.elapsed_seconds <= 0.0 {
            return;
        }

        let slices = self.config.slices.max(1);
        if self.next_slice == 0 {
            self.building_wind_deg = wrap_deg_180(frame.elapsed_seconds * 0.22);
            self.building_sun_az = self.config.sun_azimuth;
            self.building_sun_el = self.config.sun_elevation;
        }

        let bake_uniform = self.distant_uniform(
            frame.camera,
            16.0 / 9.0,
            1.0,
            self.building_wind_deg,
            self.building_sun_az,
            self.building_sun_el,
        );
        gpu.queue.write_buffer(
            &self.band_bake_uniform,
            0,
            bytemuck::bytes_of(&bake_uniform),
        );

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("space-lab-block-cloud-slice-update-encoder"),
            });
        self.encode_band_slice(
            &mut encoder,
            &self.band_views[self.band_build_idx],
            self.next_slice,
            slices,
            self.next_slice == 0,
        );
        gpu.queue.submit(std::iter::once(encoder.finish()));

        self.next_slice += 1;
        if self.next_slice >= slices {
            let finished = self.band_build_idx;
            let recycled = self.band_prev_idx;
            self.band_prev_idx = self.band_curr_idx;
            self.band_curr_idx = finished;
            self.band_build_idx = recycled;
            self.next_slice = 0;
            self.completed_cycles += 1;
            self.rebuild_sky_bind_group(&gpu.device);
        }
    }

    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String> {
        let aspect = frame.viewport[0].max(1) as f32 / frame.viewport[1].max(1) as f32;
        match self.config.mode {
            ViewMode::Near => {
                let (forward, right, up) = frame.camera.basis();
                let sun = sun_direction(self.config.sun_azimuth, self.config.sun_elevation);
                let uniform = VoxelUniform {
                    view_projection: frame.camera.view_projection(aspect).to_cols_array_2d(),
                    cam_right: right.extend(0.0).to_array(),
                    cam_up: up.extend(0.0).to_array(),
                    cam_to_eye: (-forward).extend(0.0).to_array(),
                    sun_and_warmth: [sun.x, sun.y, sun.z, self.config.warmth],
                    controls: [self.config.haze, self.config.exposure, 0.0, 0.0],
                };
                gpu.queue
                    .write_buffer(&self.near_uniform, 0, bytemuck::bytes_of(&uniform));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("space-lab-block-cloud-near-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(NEAR_CLEAR_COLOR),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.near_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.near_pipeline);
                pass.set_bind_group(0, &self.near_bind_group, &[]);
                pass.set_vertex_buffer(0, self.near_mesh.vertices.slice(..));
                pass.set_index_buffer(self.near_mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.near_mesh.index_count, 0, 0..1);
            }
            ViewMode::Sky | ViewMode::Atlas => {
                let crossfade = if frame.elapsed_seconds <= 0.0 {
                    1.0
                } else {
                    (self.next_slice as f32) / (self.config.slices.max(1) as f32)
                };
                let uniform = self.distant_uniform(
                    frame.camera,
                    aspect,
                    crossfade,
                    0.0,
                    self.config.sun_azimuth,
                    self.config.sun_elevation,
                );
                gpu.queue
                    .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(&uniform));
                let pipeline = if self.config.mode == ViewMode::Sky {
                    &self.sky_pipeline
                } else {
                    &self.atlas_inspect_pipeline
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("space-lab-block-cloud-sky-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &self.sky_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        Ok(())
    }

    fn summary(&self) -> String {
        let stats_source = if self.config.mode == ViewMode::Near {
            &self.near_mesh.clouds
        } else {
            &self.prototypes_gpu.stats
        };
        let clouds_summary: Vec<String> = stats_source
            .iter()
            .enumerate()
            .map(|(index, stats)| {
                format!(
                    "{}({}):blocks={}(4u={},2u={},1u={}),faces={},culled={},top={:.0}",
                    index,
                    stats.archetype.name(),
                    stats.blocks,
                    stats.coarse_blocks,
                    stats.medium_blocks,
                    stats.fine_blocks,
                    stats.faces,
                    stats.culled_interior_faces,
                    stats.top_height
                )
            })
            .collect();
        format!(
            "experiment=block-cloud hypothesis=multiview_equirect_block_clouds mode={} archetype={} layer={} slices={} seed={} erosion={:.3} grid={}x{}x{} atlas={}x{}({}x{}x{}views) band={}x{}(0.25..9.25deg) sun_azimuth={:.1} sun_elevation={:.1} haze={:.3} warmth={:.3} exposure={:.3} prototypes=[{}] target_format={:?} yaw={:.1} pitch={:.1} distance={:.1} fov={:.1}",
            self.config.mode.name(),
            self.config.archetype.name(),
            self.config.layer.name(),
            self.config.slices,
            self.config.seed,
            self.config.erosion,
            GRID_X,
            GRID_Y,
            GRID_Z,
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            PROTOTYPE_COUNT,
            ATLAS_AZIMUTH_VIEWS,
            ATLAS_ELEVATION_VIEWS,
            self.band_width,
            BAND_HEIGHT,
            self.config.sun_azimuth,
            self.config.sun_elevation,
            self.config.haze,
            self.config.warmth,
            self.config.exposure,
            clouds_summary.join(";"),
            self.target_format,
            self.camera.yaw,
            self.camera.pitch,
            self.camera.distance,
            self.camera.fov_y,
        )
    }
}

fn default_camera_for(config: &BlockCloudConfig) -> OrbitCamera {
    let mut camera = match config.mode {
        ViewMode::Sky | ViewMode::Atlas => OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, -17.6, 55.0),
        ViewMode::Near => {
            let target = config.target.map(Vec3::from_array).unwrap_or(Vec3::new(
                0.0,
                BASE_HEIGHT + 11.0,
                0.0,
            ));
            let distance = 76.0 + 50.0 * (config.count.saturating_sub(1)) as f32;
            OrbitCamera::new(target, distance, 28.0, -10.0, 45.0)
        }
    };
    arguments::apply_camera(
        &mut camera,
        config.yaw,
        config.pitch,
        config.distance,
        config.fov,
        config.target,
    );
    camera
}

pub(crate) fn ortho_view_projection(
    center: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    half_width: f32,
    half_height: f32,
    half_depth: f32,
) -> Mat4 {
    let row0 = Vec4::new(
        right.x / half_width,
        right.y / half_width,
        right.z / half_width,
        -center.dot(right) / half_width,
    );
    let row1 = Vec4::new(
        up.x / half_height,
        up.y / half_height,
        up.z / half_height,
        -center.dot(up) / half_height,
    );
    let inv_depth = 1.0 / (2.0 * half_depth);
    let row2 = Vec4::new(
        forward.x * inv_depth,
        forward.y * inv_depth,
        forward.z * inv_depth,
        (-center.dot(forward) + half_depth) * inv_depth,
    );
    let row3 = Vec4::new(0.0, 0.0, 0.0, 1.0);
    Mat4::from_cols(row0, row1, row2, row3).transpose()
}

fn sun_direction(azimuth_deg: f32, elevation_deg: f32) -> Vec3 {
    let az = azimuth_deg.to_radians();
    let el = elevation_deg.to_radians();
    Vec3::new(az.sin() * el.cos(), el.sin(), -az.cos() * el.cos()).normalize()
}

fn wrap_deg_180(angle: f32) -> f32 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}

fn upload_near_mesh(
    device: &wgpu::Device,
    seed: u32,
    count: u32,
    erosion: f32,
    choice: ArchetypeChoice,
) -> Result<NearMeshGpu, String> {
    use wgpu::util::DeviceExt;
    let scene = build_near_scene(seed, count, erosion, choice);
    let index_count = u32::try_from(scene.indices.len())
        .map_err(|_| "方块云近景实验的索引数超出 u32 范围".to_string())?;
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-near-vertices"),
        contents: bytemuck::cast_slice(&scene.vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-near-indices"),
        contents: bytemuck::cast_slice(&scene.indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    Ok(NearMeshGpu {
        vertices,
        indices,
        index_count,
        clouds: scene.clouds,
    })
}

fn upload_prototype_library(
    device: &wgpu::Device,
    prototypes: &[PrototypeMesh],
) -> Result<PrototypeLibraryGpu, String> {
    use wgpu::util::DeviceExt;
    let mut all_vertices = Vec::new();
    let mut all_indices = Vec::new();
    let mut slices = Vec::with_capacity(prototypes.len());
    let mut stats = Vec::with_capacity(prototypes.len());

    for proto in prototypes {
        let base_vertex = u32::try_from(all_vertices.len())
            .map_err(|_| "原型图集顶点数超出 u32 范围".to_string())?;
        let first_index = u32::try_from(all_indices.len())
            .map_err(|_| "原型图集索引偏移超出 u32 范围".to_string())?;
        let index_count = u32::try_from(proto.indices.len())
            .map_err(|_| "原型图集索引数超出 u32 范围".to_string())?;
        all_vertices.extend_from_slice(&proto.vertices);
        all_indices.extend(proto.indices.iter().map(|&idx| base_vertex + idx));
        slices.push(AtlasPrototypeSlice {
            first_index,
            index_count,
        });
        stats.push(proto.stats);
    }

    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-proto-vertices"),
        contents: bytemuck::cast_slice(&all_vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("space-lab-block-cloud-proto-indices"),
        contents: bytemuck::cast_slice(&all_indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    Ok(PrototypeLibraryGpu {
        vertices,
        indices,
        slices,
        stats,
    })
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn create_sky_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    atlas_geo: &wgpu::TextureView,
    atlas_occ: &wgpu::TextureView,
    atlas_sampler: &wgpu::Sampler,
    band_prev: &wgpu::TextureView,
    band_curr: &wgpu::TextureView,
    band_sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("space-lab-block-cloud-sky-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(atlas_geo),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(atlas_occ),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(atlas_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(band_prev),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(band_curr),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(band_sampler),
            },
        ],
    })
}

fn create_voxel_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &str,
    targets: &[Option<wgpu::ColorTargetState>],
    cull_mode: Option<wgpu::Face>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_voxel"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<CloudVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX_ATTRIBUTES,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_fullscreen_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_fullscreen"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_color_texture(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("space-lab-block-cloud-depth"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn seed_uniforms(seed: u32) -> [f32; 4] {
    let mut state = u64::from(seed) ^ 0x6A09_E667_F3BC_C909;
    std::array::from_fn(|_| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let bits = splitmix64(state) >> 40;
        bits as f32 / 16_777_216.0
    })
}

fn random_seed() -> u32 {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let counter = RANDOM_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = splitmix64(
        time ^ counter.wrapping_mul(0xD1B5_4A32_D192_ED03) ^ u64::from(std::process::id()),
    );
    (mixed >> 32) as u32
}

#[cfg(test)]
mod tests;
