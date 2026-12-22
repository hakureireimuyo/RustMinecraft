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
    ArchetypeChoice, BASE_HEIGHT, BY, BandQuadInstance, CLOUD_BASE_WORLD_Y, CloudArchetype,
    CloudStats, CloudVertex, ENV_DEPTH, ENV_HEIGHT, ENV_WIDTH, MAX_FIELD_DIST_M, MIN_FIELD_DIST_M,
    ORTHO_HALF_D, ORTHO_HALF_H, ORTHO_HALF_W, PROTO_CAPTURE_CENTER_Y, PROTOTYPE_COUNT,
    PrototypeMesh, WorldCloudInstance, build_distant_cloud_field, build_near_scene,
    build_prototype_library, project_field_to_band_quads,
};

static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(1);

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const CHORD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const BAND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const ATLAS_AZIMUTH_VIEWS: u32 = 32;
const ATLAS_ELEVATION_VIEWS: u32 = 7;
/// Pre-baked sky elevation angles (degrees) from above-cloud downward top-views (-14°)
/// through eye-level (0°) to below-cloud upward underside-views (+13°).
const ATLAS_SKY_ELEVATION_DEGS: [f32; 7] = [-14.0, -8.5, -3.5, 0.0, 3.5, 7.5, 13.0];

const TILE_WIDTH: u32 = 128;
const TILE_HEIGHT: u32 = 64;
const ATLAS_WIDTH: u32 = ATLAS_AZIMUTH_VIEWS * TILE_WIDTH; // 4096
const ATLAS_HEIGHT: u32 = (PROTOTYPE_COUNT as u32) * ATLAS_ELEVATION_VIEWS * TILE_HEIGHT; // 2688

const TARGET_BAND_WIDTH: u32 = 6144;
const BAND_HEIGHT: u32 = 256;
const UNIFORM_DYNAMIC_STRIDE: u64 = 256;
const INITIAL_QUAD_CAPACITY: usize = 4096;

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

const QUAD_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
    2 => Float32x4,
];

pub(super) const NAME: &str = "block-cloud";
pub(super) const DESCRIPTION: &str =
    "风格化方块云系：四向正交网格粗长方盒、32方位视线图集与4.8..90km画家算法子母簇叠绘";
pub(super) const HELP: &str =
    "  block-cloud --seed --mode sky|near|atlas --player-y -500..4000 --archetype auto|cumulus|stratocumulus|tower --layer all|1|2|3|1+3 --slices 1..64 --count 1..5 --erosion 0..1 --sun-azimuth --sun-elevation --haze --warmth --exposure --yaw --pitch --distance --fov --target
    --mode sky（默认）：所有云块在世界 XZ 平面严格锁死 0/90/180/270° 四个正交朝向对齐方块坐标轴，配合 32 档视线方位图集在 4.8..90km 按距离由远及近贴片叠绘（画家算法）。
    --player-y 设置玩家世界高度（默认 120m，云底在 1000m）；view 窗口支持 W/S 或 ↑/↓ 升降玩家高度、M 切模式、N 换种子、[ / ] 转太阳。
    space-lab capture block-cloud --seed 7 --mode sky --player-y 120 --width 640 --height 360";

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

    pub const fn mask(self) -> [bool; 3] {
        match self {
            Self::All => [true, true, true],
            Self::First => [true, false, false],
            Self::Second => [false, true, false],
            Self::Third => [false, false, true],
            Self::WithoutMiddle => [true, false, true],
        }
    }

    const fn visibility(self) -> [f32; 3] {
        let [a, b, c] = self.mask();
        [a as u8 as f32, b as u8 as f32, c as u8 as f32]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockCloudConfig {
    pub seed: u32,
    pub mode: ViewMode,
    pub player_y: f32,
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
            player_y: 120.0,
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
                "--player-y" => {
                    config.player_y = arguments::ranged_f32(flag, value, -500.0, 4_000.0)?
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
                                "`--layer` 收到 `{value}`；请用 1（>34km）、2（14..34km）、3（4.5..14km）、1+3 或 all"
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
                        "block-cloud 不接受选项 `{other}`；可用 --mode sky|near|atlas 切换观察模式，用 --player-y 调整玩家世界高度"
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
    projection: [f32; 4],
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

#[derive(Clone, Copy, Debug)]
struct BandState {
    player_y: f32,
    wind_x_m: f32,
    sun_az: f32,
    sun_el: f32,
    window_deg: [f32; 2],
    quad_count: u32,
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
    chord_bake_pipeline: wgpu::RenderPipeline,
    atlas_bake_bind_group: wgpu::BindGroup,
    atlas_bake_uniforms: wgpu::Buffer,
    atlas_depth_view: wgpu::TextureView,
    atlas_geo_view: wgpu::TextureView,
    atlas_occ_view: wgpu::TextureView,
    atlas_chord_view: wgpu::TextureView,
    atlas_sampler: wgpu::Sampler,
    prototypes_gpu: PrototypeLibraryGpu,

    cloud_field: Vec<WorldCloudInstance>,
    band_quad_buffer: wgpu::Buffer,
    band_quad_capacity: usize,

    band_width: u32,
    band_splat_pipeline: wgpu::RenderPipeline,
    band_bake_bind_group: wgpu::BindGroup,
    band_bake_uniform: wgpu::Buffer,
    // Double-buffered equirectangular band (zero crossfade blur):
    band_views: [wgpu::TextureView; 2],
    band_sampler: wgpu::Sampler,
    band_display_idx: usize,
    band_build_idx: usize,
    display_state: BandState,
    building_state: BandState,
    next_slice: u32,
    needs_seed_rebuild: bool,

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
            entries: &[uniform_entry(0)],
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
            true,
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
            true,
        );
        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let chord_bake_pipeline = create_voxel_pipeline(
            device,
            &atlas_bake_pipeline_layout,
            &voxel_shader,
            "fs_chord_bake",
            &[Some(wgpu::ColorTargetState {
                format: CHORD_FORMAT,
                blend: Some(additive_blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            None,
            false,
        );

        let atlas_usages =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let atlas_geo_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-geo",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            atlas_usages,
        )
        .1;
        let atlas_occ_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-occ",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            ATLAS_FORMAT,
            atlas_usages,
        )
        .1;
        let atlas_chord_view = create_color_texture(
            device,
            "space-lab-block-cloud-atlas-chord",
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            CHORD_FORMAT,
            atlas_usages,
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
        let band_usages =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let band0_view = create_color_texture(
            device,
            "space-lab-block-cloud-band-0",
            band_width,
            BAND_HEIGHT,
            BAND_FORMAT,
            band_usages,
        )
        .1;
        let band1_view = create_color_texture(
            device,
            "space-lab-block-cloud-band-1",
            band_width,
            BAND_HEIGHT,
            BAND_FORMAT,
            band_usages,
        )
        .1;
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
                texture_entry(3),
                sampler_entry(4),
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
                    resource: wgpu::BindingResource::TextureView(&atlas_chord_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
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
        let band_splat_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("space-lab-block-cloud-band-splat-pipeline"),
            layout: Some(&band_bake_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &distant_shader,
                entry_point: Some("vs_band_splat"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<BandQuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD_INSTANCE_ATTRIBUTES,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &distant_shader,
                entry_point: Some("fs_band_splat"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: BAND_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space-lab-block-cloud-sky-layout"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                sampler_entry(4),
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
        let cloud_field = build_distant_cloud_field(config.seed);
        let band_quad_capacity = INITIAL_QUAD_CAPACITY.max(cloud_field.len() + 256);
        let band_quad_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space-lab-block-cloud-band-quads"),
            size: (band_quad_capacity * std::mem::size_of::<BandQuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let near_depth_view = create_depth_view(device, common.width, common.height);
        let band_views = [band0_view, band1_view];
        let sky_bind_group = create_sky_bind_group(
            device,
            &sky_layout,
            &sky_uniform,
            &atlas_geo_view,
            &atlas_occ_view,
            &atlas_chord_view,
            &atlas_sampler,
            &band_views[0],
            &band_sampler,
        );

        let seed_vec = seed_uniforms(config.seed);
        let dummy_state = BandState {
            player_y: config.player_y,
            wind_x_m: 0.0,
            sun_az: config.sun_azimuth,
            sun_el: config.sun_elevation,
            window_deg: [0.5, 14.0],
            quad_count: 0,
        };
        let camera = default_camera_for(config, dummy_state.window_deg);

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
            chord_bake_pipeline,
            atlas_bake_bind_group,
            atlas_bake_uniforms,
            atlas_depth_view,
            atlas_geo_view,
            atlas_occ_view,
            atlas_chord_view,
            atlas_sampler,
            prototypes_gpu,
            cloud_field,
            band_quad_buffer,
            band_quad_capacity,
            band_width,
            band_splat_pipeline,
            band_bake_bind_group,
            band_bake_uniform,
            band_views,
            band_sampler,
            band_display_idx: 0,
            band_build_idx: 1,
            display_state: dummy_state,
            building_state: dummy_state,
            next_slice: 0,
            needs_seed_rebuild: false,
            sky_layout,
            sky_pipeline,
            atlas_inspect_pipeline,
            sky_uniform,
            sky_bind_group,
            seed_vec,
        };
        space.bake_atlas_and_initial_band(gpu);
        space.camera = default_camera_for(config, space.display_state.window_deg);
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
            &self.atlas_chord_view,
            &self.atlas_sampler,
            &self.band_views[self.band_display_idx],
            &self.band_sampler,
        );
    }

    fn write_atlas_tile_uniforms(&self, gpu: &Gpu) {
        let total_tiles =
            PROTOTYPE_COUNT * (ATLAS_AZIMUTH_VIEWS as usize) * (ATLAS_ELEVATION_VIEWS as usize);
        let mut raw = vec![0u8; total_tiles * (UNIFORM_DYNAMIC_STRIDE as usize)];
        let center = Vec3::new(0.0, PROTO_CAPTURE_CENTER_Y, 0.0);
        let mut tile_index = 0usize;

        for _proto in 0..PROTOTYPE_COUNT {
            for &sky_el_deg in &ATLAS_SKY_ELEVATION_DEGS {
                let (sin_el, cos_el) = sky_el_deg.to_radians().sin_cos();
                for az_idx in 0..ATLAS_AZIMUTH_VIEWS {
                    let phi =
                        (az_idx as f32) * std::f32::consts::TAU / (ATLAS_AZIMUTH_VIEWS as f32);
                    let to_eye =
                        Vec3::new(phi.sin() * cos_el, -sin_el, phi.cos() * cos_el).normalize();
                    let forward = -to_eye;
                    let right = forward.cross(Vec3::Y).normalize();
                    let up = right.cross(forward).normalize();
                    let vp = ortho_view_projection(
                        center,
                        right,
                        up,
                        forward,
                        ORTHO_HALF_W,
                        ORTHO_HALF_H,
                        ORTHO_HALF_D,
                    );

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

    fn prepare_band_quads(&mut self, gpu: &Gpu, wind_x_m: f32) -> BandState {
        let (window_deg, quads) = project_field_to_band_quads(
            &self.cloud_field,
            self.config.player_y,
            wind_x_m,
            self.config.layer.mask(),
            &ATLAS_SKY_ELEVATION_DEGS,
            ATLAS_AZIMUTH_VIEWS,
        );
        if quads.len() > self.band_quad_capacity {
            self.band_quad_capacity = quads.len().next_power_of_two();
            self.band_quad_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("space-lab-block-cloud-band-quads"),
                size: (self.band_quad_capacity * std::mem::size_of::<BandQuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !quads.is_empty() {
            gpu.queue
                .write_buffer(&self.band_quad_buffer, 0, bytemuck::cast_slice(&quads));
        }
        BandState {
            player_y: self.config.player_y,
            wind_x_m,
            sun_az: self.config.sun_azimuth,
            sun_el: self.config.sun_elevation,
            window_deg,
            quad_count: quads.len() as u32,
        }
    }

    fn distant_uniform(
        &self,
        camera: OrbitCamera,
        aspect: f32,
        state: BandState,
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
                state.player_y,
                state.wind_x_m,
            ],
            light: [
                state.sun_az.to_radians(),
                state.sun_el.to_radians(),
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
            projection: [
                state.window_deg[0],
                state.window_deg[1],
                CLOUD_BASE_WORLD_Y,
                state.quad_count as f32,
            ],
        }
    }

    fn encode_band_slice(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        slice: u32,
        total_slices: u32,
        quad_count: u32,
    ) {
        let total = total_slices.max(1);
        let x0 = (slice * self.band_width) / total;
        let x1 = ((slice + 1) * self.band_width) / total;
        if x1 <= x0 {
            return;
        }
        // Clear the entire band buffer once at `slice == 0`, then preserve prior slices via `Load`.
        let load = if slice == 0 {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space-lab-block-cloud-band-splat-pass"),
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
        if quad_count > 0 {
            pass.set_pipeline(&self.band_splat_pipeline);
            pass.set_bind_group(0, &self.band_bake_bind_group, &[]);
            pass.set_vertex_buffer(0, self.band_quad_buffer.slice(..));
            pass.draw(0..6, 0..quad_count);
        }
    }

    fn draw_all_atlas_tiles<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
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
                        proto_slice.first_index..proto_slice.first_index + proto_slice.index_count,
                        0,
                        0..1,
                    );
                    tile_index += 1;
                }
            }
        }
    }

    fn bake_atlas_and_initial_band(&mut self, gpu: &Gpu) {
        self.write_atlas_tile_uniforms(gpu);
        let initial_state = self.prepare_band_quads(gpu, 0.0);
        self.display_state = initial_state;
        self.building_state = initial_state;

        let bake_uniform = self.distant_uniform(self.camera, 16.0 / 9.0, initial_state);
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
                label: Some("space-lab-block-cloud-atlas-geo-pass"),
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
            self.draw_all_atlas_tiles(&mut pass);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space-lab-block-cloud-atlas-chord-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.atlas_chord_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.chord_bake_pipeline);
            self.draw_all_atlas_tiles(&mut pass);
        }

        let slices = self.config.slices.max(1);
        for slice in 0..slices {
            self.encode_band_slice(
                &mut encoder,
                &self.band_views[self.band_display_idx],
                slice,
                slices,
                initial_state.quad_count,
            );
        }

        gpu.queue.submit(std::iter::once(encoder.finish()));
        self.next_slice = 0;
        self.needs_seed_rebuild = false;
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
        self.cloud_field = build_distant_cloud_field(self.config.seed);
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
        " | W/S or Up/Down player-y | M mode | N seed | [ ] sun"
    }

    fn key_pressed(&mut self, key: winit::keyboard::KeyCode) -> bool {
        match key {
            winit::keyboard::KeyCode::KeyM => {
                self.config.mode = self.config.mode.next();
                self.camera = default_camera_for(&self.config, self.display_state.window_deg);
                true
            }
            winit::keyboard::KeyCode::KeyW | winit::keyboard::KeyCode::ArrowUp => {
                self.config.player_y = (self.config.player_y + 180.0).clamp(-500.0, 4_000.0);
                self.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::KeyS | winit::keyboard::KeyCode::ArrowDown => {
                self.config.player_y = (self.config.player_y - 180.0).clamp(-500.0, 4_000.0);
                self.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::BracketLeft => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth - 15.0);
                self.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::BracketRight => {
                self.config.sun_azimuth = wrap_deg_180(self.config.sun_azimuth + 15.0);
                self.next_slice = 0;
                true
            }
            winit::keyboard::KeyCode::KeyN => {
                self.config.seed = random_seed();
                self.seed_vec = seed_uniforms(self.config.seed);
                self.needs_seed_rebuild = true;
                true
            }
            _ => false,
        }
    }

    fn update(&mut self, gpu: &Gpu, frame: &SpaceFrame) {
        if self.needs_seed_rebuild {
            let _ = self.regenerate_seed(gpu, self.config.seed);
        }
        if self.config.mode != ViewMode::Sky || frame.elapsed_seconds <= 0.0 {
            return;
        }

        let slices = self.config.slices.max(1);
        if self.next_slice == 0 {
            // Translate clusters along world +X (Eastward) so the world XZ block grid never rotates.
            let wind_x_m = frame.elapsed_seconds * 28.0;
            self.building_state = self.prepare_band_quads(gpu, wind_x_m);
        }

        let bake_uniform = self.distant_uniform(frame.camera, 16.0 / 9.0, self.building_state);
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
            self.building_state.quad_count,
        );
        gpu.queue.submit(std::iter::once(encoder.finish()));

        self.next_slice += 1;
        if self.next_slice >= slices {
            // Atomic snap swap: zero crossfade blur!
            std::mem::swap(&mut self.band_display_idx, &mut self.band_build_idx);
            self.display_state = self.building_state;
            self.next_slice = 0;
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
            ViewMode::Sky => {
                let uniform = self.distant_uniform(frame.camera, aspect, self.display_state);
                gpu.queue
                    .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(&uniform));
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
                pass.set_pipeline(&self.sky_pipeline);
                pass.set_bind_group(0, &self.sky_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            ViewMode::Atlas => {
                let uniform = self.distant_uniform(frame.camera, aspect, self.display_state);
                gpu.queue
                    .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(&uniform));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("space-lab-block-cloud-atlas-inspect-pass"),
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
                pass.set_pipeline(&self.atlas_inspect_pipeline);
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
                    "{}({}):blocks={},boxes={},layers={},faces={},culled={},top={:.1}",
                    index,
                    stats.archetype.name(),
                    stats.coarse_blocks,
                    stats.merged_boxes,
                    stats.active_layers,
                    stats.faces,
                    stats.culled_interior_faces,
                    stats.top_height
                )
            })
            .collect();
        format!(
            "experiment=block-cloud hypothesis=painter_splat_xz_cloudscape mode={} player_y={:.1} cloud_y={:.1} archetype={} layer={} slices={} crossfade=off seed={} erosion={:.3} field_instances={} splat_quads={} depth_km={:.1}..{:.1} envelope={:.0}x{:.0}x{:.0}(layers={}) atlas={}x{}({}x{}xz_x{}el) band={}x{}({:.2}..{:.2}deg) sun_azimuth={:.1} sun_elevation={:.1} haze={:.3} warmth={:.3} exposure={:.3} prototypes=[{}] target_format={:?} yaw={:.1} pitch={:.1} distance={:.1} fov={:.1}",
            self.config.mode.name(),
            self.config.player_y,
            CLOUD_BASE_WORLD_Y,
            self.config.archetype.name(),
            self.config.layer.name(),
            self.config.slices,
            self.config.seed,
            self.config.erosion,
            self.cloud_field.len(),
            self.display_state.quad_count,
            MIN_FIELD_DIST_M * 0.001,
            MAX_FIELD_DIST_M * 0.001,
            ENV_WIDTH,
            ENV_HEIGHT,
            ENV_DEPTH,
            BY,
            ATLAS_WIDTH,
            ATLAS_HEIGHT,
            PROTOTYPE_COUNT,
            ATLAS_AZIMUTH_VIEWS,
            ATLAS_ELEVATION_VIEWS,
            self.band_width,
            BAND_HEIGHT,
            self.display_state.window_deg[0],
            self.display_state.window_deg[1],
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

fn default_camera_for(config: &BlockCloudConfig, band_window: [f32; 2]) -> OrbitCamera {
    let mut camera = match config.mode {
        ViewMode::Sky => {
            let mid_band = 0.5 * (band_window[0] + band_window[1]);
            let default_pitch = (-mid_band - 8.0).clamp(-35.0, 35.0);
            OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, default_pitch, 55.0)
        }
        ViewMode::Atlas => OrbitCamera::new(Vec3::ZERO, 8.0, 0.0, -17.6, 55.0),
        ViewMode::Near => {
            let target = config.target.map(Vec3::from_array).unwrap_or(Vec3::new(
                0.0,
                BASE_HEIGHT + 11.0,
                0.0,
            ));
            let distance = 112.0 + 76.0 * (config.count.saturating_sub(1)) as f32;
            OrbitCamera::new(target, distance, 28.0, -8.0, 45.0)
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
    atlas_chord: &wgpu::TextureView,
    atlas_sampler: &wgpu::Sampler,
    band_display: &wgpu::TextureView,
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
                resource: wgpu::BindingResource::TextureView(atlas_chord),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(atlas_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(band_display),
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
    use_depth: bool,
) -> wgpu::RenderPipeline {
    let depth_stencil = use_depth.then_some(wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Less),
        stencil: Default::default(),
        bias: Default::default(),
    });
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
        depth_stencil,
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
