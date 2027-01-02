//! 管线创建：每种调试模式一条渲染管线。
//!
//! 它们共用同一个顶点着色器和顶点布局，只换：
//! - 片元入口（`fs_textured` / `fs_ao` / ...）
//! - 光栅化状态（线框模式用 `PolygonMode::Line` + 关闭背面剔除）
//!
//! 做成多条管线而不是在 shader 里 `if mode == 1`，有两个好处：
//! 1. 没有分支开销，且驱动能针对每种模式单独优化
//! 2. 切换模式只改一次 `set_pipeline`，不影响几何数据的可比性
//!
//! ⚠️ `PolygonMode::Line` 需要设备特性 `POLYGON_MODE_LINE`，
//! 不是所有后端都支持（WebGL 就没有），所以启动时探测一次。

use crate::gpu::GpuContext;
use crate::gpu::buffer::vertex_layout;
use crate::render_mode::RenderMode;
use lighting_core::layout;

#[cfg(test)]
mod tests;

/// 深度缓冲格式。`Depth32Float` 精度高、带宽适中。
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// 场景渲染目标：HDR，后处理之前保留高光与泛光源。
pub const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

// 主场景使用多重采样。阴影贴图和后处理保持单采样。
pub(super) fn scene_samples() -> u32 {
    static SAMPLES: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SAMPLES.get_or_init(|| {
        if !crate::paths::IS_DIST && std::env::var_os("MC_NO_MSAA").is_some() {
            1
        } else {
            4
        }
    })
}

fn scene_multisample() -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count: scene_samples(),
        ..Default::default()
    }
}

// 单采样的 textureLoad 最后一项为 mip 层，多采样时为覆盖样本下标。
pub(super) fn scene_shader(source: &str) -> wgpu::ShaderSource<'static> {
    let samples = scene_samples();
    let depth = if samples == 1 {
        "texture_depth_2d"
    } else {
        "texture_depth_multisampled_2d"
    };
    let shader =
        format!("alias SceneDepth = {depth};\nconst SCENE_SAMPLES = {samples}i;\n{source}");
    wgpu::ShaderSource::Wgsl(shader.into())
}

pub struct ChunkPipelines {
    /// group 0：每帧的相机 uniform
    pub globals_layout: wgpu::BindGroupLayout,
    /// group 1：方块贴图（纹理数组）+ 采样器
    pub atlas_layout: wgpu::BindGroupLayout,
    /// group 2：每个聚簇的原点 uniform
    pub cluster_layout: wgpu::BindGroupLayout,
    pub cascade_layout: wgpu::BindGroupLayout,
    pub shadow_layout: wgpu::BindGroupLayout,
    pub vegetation_layout: wgpu::BindGroupLayout,
    pub sky_pipeline: wgpu::RenderPipeline,
    pub mellow_sky_pipeline: wgpu::RenderPipeline,
    pub shadow_pipeline: wgpu::RenderPipeline,
    pub water_depth_layout: wgpu::BindGroupLayout,
    pub water_pipeline: wgpu::RenderPipeline,
    pub mellow_water_pipeline: wgpu::RenderPipeline,
    pub translucent_pipeline: wgpu::RenderPipeline,
    pub translucent_snapshot_pipeline: wgpu::RenderPipeline,
    pub mellow_translucent_pipeline: wgpu::RenderPipeline,
    pub mellow_translucent_snapshot_pipeline: wgpu::RenderPipeline,
    pub classic_translucent: wgpu::RenderPipeline,
    pub classic_translucent_snapshot: wgpu::RenderPipeline,
    pub vegetation_pipeline: wgpu::RenderPipeline,
    pub mellow_vegetation_pipeline: wgpu::RenderPipeline,
    pub classic_vegetation: wgpu::RenderPipeline,
    pub classic: wgpu::RenderPipeline,
    pub classic_snapshot: wgpu::RenderPipeline,
    pub mellow_textured_pipeline: wgpu::RenderPipeline,
    pub mellow_textured_snapshot_pipeline: wgpu::RenderPipeline,
    /// 下标 = `RenderMode as usize`
    pipelines: Vec<wgpu::RenderPipeline>,
    snapshot_pipelines: Vec<wgpu::RenderPipeline>,
}

impl ChunkPipelines {
    pub fn get(&self, mode: RenderMode) -> &wgpu::RenderPipeline {
        &self.pipelines[mode as usize]
    }

    pub fn get_snapshot(&self, mode: RenderMode) -> &wgpu::RenderPipeline {
        &self.snapshot_pipelines[mode as usize]
    }
}

// 天空只共享全局 uniform 和光照函数，独立编译，避免云算法依赖区块材质或实例布局。
fn create_sky_pipeline_with(
    gpu: &GpuContext,
    globals_layout: &wgpu::BindGroupLayout,
    label: &str,
    light_wgsl: &str,
    sky_wgsl: &str,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: scene_shader(
                &[
                    include_str!("../../shaders/lighting.wgsl"),
                    light_wgsl,
                    include_str!("../../shaders/cloud.wgsl"),
                    sky_wgsl,
                ]
                .join("\n"),
            ),
        });
    let sky_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(globals_layout)],
            immediate_size: 0,
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&sky_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Equal),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: scene_multisample(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sky"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}

fn create_sky_pipeline(
    gpu: &GpuContext,
    globals_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    create_sky_pipeline_with(
        gpu,
        globals_layout,
        "sky",
        lighting_core::LIGHT,
        include_str!("../../shaders/sky.wgsl"),
    )
}

fn create_mellow_sky_pipeline(
    gpu: &GpuContext,
    globals_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let sky_light = mellow_core::sky_light_shader("globals.camera_pos_far.xyz");
    create_sky_pipeline_with(
        gpu,
        globals_layout,
        "mellow-sky",
        &sky_light,
        mellow_core::SKY,
    )
}

pub(super) fn lighting_shader() -> String {
    [
        include_str!("../../shaders/lighting.wgsl"),
        lighting_core::LIGHT,
        include_str!("../../shaders/transmission.wgsl"),
        include_str!("../../shaders/local_lights.wgsl"),
        &layout::addressing(layout::LOCAL_LAYOUT, layout::SUN_LAYOUT, false),
        lighting_core::visibility::WGSL,
        lighting_core::NO_TRACE,
        lighting_core::NO_METRICS,
        lighting_core::VOLUMES,
    ]
    .join("\n")
}

fn mellow_lighting_shader() -> String {
    let surface_light = mellow_core::surface_light_shader("globals.camera_pos_far.xyz");
    [
        include_str!("../../shaders/lighting.wgsl"),
        surface_light.as_str(),
        include_str!("../../shaders/transmission.wgsl"),
        include_str!("../../shaders/local_lights.wgsl"),
        &layout::addressing(layout::LOCAL_LAYOUT, layout::SUN_LAYOUT, false),
        lighting_core::visibility::WGSL,
        lighting_core::NO_TRACE,
        lighting_core::NO_METRICS,
        lighting_core::VOLUMES,
    ]
    .join("\n")
}

fn chunk_shader() -> String {
    [
        lighting_shader().as_str(),
        include_str!("../../shaders/chunk.wgsl"),
        include_str!("../../shaders/material.wgsl"),
    ]
    .join("\n")
}

fn mellow_chunk_shader() -> String {
    [
        mellow_lighting_shader().as_str(),
        include_str!("../../shaders/chunk.wgsl"),
        include_str!("../../shaders/material.wgsl"),
    ]
    .join("\n")
}

pub fn create_chunk_pipelines(gpu: &GpuContext) -> ChunkPipelines {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("chunk-shader"),
            source: scene_shader(&chunk_shader()),
        });
    let mellow_shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mellow-chunk-shader"),
            source: scene_shader(&mellow_chunk_shader()),
        });

    // group 0 / binding 0：uniform buffer
    let globals_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals-bind-group-layout"),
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

    let shadow_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-map-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

    let vegetation_shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vegetation-shader"),
            source: wgpu::ShaderSource::Wgsl(
                [
                    lighting_shader().as_str(),
                    include_str!("../../shaders/vegetation.wgsl"),
                ]
                .join("\n")
                .into(),
            ),
        });
    let mellow_vegetation_shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mellow-vegetation-shader"),
            source: wgpu::ShaderSource::Wgsl(
                [
                    mellow_lighting_shader().as_str(),
                    include_str!("../../shaders/vegetation.wgsl"),
                ]
                .join("\n")
                .into(),
            ),
        });
    let vegetation_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vegetation-instance-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
    let make_vegetation = |module: &wgpu::ShaderModule, entry, shadow| {
        let vegetation_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("vegetation-pipeline-layout"),
                    bind_group_layouts: &[
                        Some(&globals_layout),
                        Some(&vegetation_layout),
                        None,
                        shadow,
                    ],
                    immediate_size: 0,
                });
        gpu.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("vegetation-pipeline"),
                layout: Some(&vegetation_pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: scene_multisample(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_FORMAT,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    };
    let vegetation_pipeline = make_vegetation(&vegetation_shader, "fs_main", Some(&shadow_layout));
    let mellow_vegetation_pipeline =
        make_vegetation(&mellow_vegetation_shader, "fs_main", Some(&shadow_layout));
    let classic_vegetation = make_vegetation(&vegetation_shader, "fs_classic", None);

    let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    };
    let atlas_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("block-material-layout"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(8),
            ],
        });

    // group 2：共享原点 storage buffer（顶点着色器按 instance_index 取原点）
    let cluster_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cluster-origin-bind-group-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

    // group 3（阴影 pass）：当前级联的光空间矩阵
    let cascade_layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-cascade-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

    let shadow_pass_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-pass-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&atlas_layout),
                Some(&cluster_layout),
                Some(&cascade_layout),
            ],
            immediate_size: 0,
        });
    let shadow_pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sun-shadow-pipeline"),
            layout: Some(&shadow_pass_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 1.5,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });

    let water_depth_layout =
        gpu.device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("water-depth-layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: scene_samples() > 1,
                    },
                    count: None,
                }],
            });
    let sky_pipeline = create_sky_pipeline(gpu, &globals_layout);
    let mellow_sky_pipeline = create_mellow_sky_pipeline(gpu, &globals_layout);

    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("chunk-pipeline-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&atlas_layout),
                Some(&cluster_layout),
                Some(&shadow_layout),
            ],
            immediate_size: 0,
        });

    let unlit_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("chunk-no-shadow-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&atlas_layout),
                Some(&cluster_layout),
            ],
            immediate_size: 0,
        });
    let classic_pipeline = |cull| {
        create_mode_pipeline(
            &gpu.device,
            &shader,
            &unlit_layout,
            "fs_classic",
            Some(RenderMode::Textured),
            false,
            cull,
        )
    };
    let classic = classic_pipeline(true);
    let classic_snapshot = classic_pipeline(false);
    let translucent_pipeline = create_mode_pipeline(
        &gpu.device,
        &shader,
        &layout,
        "fs_translucent",
        None,
        false,
        true,
    );
    let translucent_snapshot_pipeline = create_mode_pipeline(
        &gpu.device,
        &shader,
        &layout,
        "fs_translucent",
        None,
        false,
        false,
    );
    let mellow_translucent_pipeline = create_mode_pipeline(
        &gpu.device,
        &mellow_shader,
        &layout,
        "fs_translucent",
        None,
        false,
        true,
    );
    let mellow_translucent_snapshot_pipeline = create_mode_pipeline(
        &gpu.device,
        &mellow_shader,
        &layout,
        "fs_translucent",
        None,
        false,
        false,
    );
    let classic_translucent = create_mode_pipeline(
        &gpu.device,
        &shader,
        &unlit_layout,
        "fs_classic_translucent",
        None,
        false,
        true,
    );
    let classic_translucent_snapshot = create_mode_pipeline(
        &gpu.device,
        &shader,
        &unlit_layout,
        "fs_classic_translucent",
        None,
        false,
        false,
    );
    let water_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water-pipeline-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&atlas_layout),
                Some(&cluster_layout),
                Some(&water_depth_layout),
            ],
            immediate_size: 0,
        });
    let water_pipeline = create_mode_pipeline(
        &gpu.device,
        &shader,
        &water_layout,
        "fs_water",
        None,
        false,
        false,
    );
    let mellow_water_pipeline = create_mode_pipeline(
        &gpu.device,
        &mellow_shader,
        &water_layout,
        "fs_water",
        None,
        false,
        false,
    );
    let mellow_textured_pipeline = create_mode_pipeline(
        &gpu.device,
        &mellow_shader,
        &layout,
        RenderMode::Textured.entry_point(),
        Some(RenderMode::Textured),
        false,
        true,
    );
    let mellow_textured_snapshot_pipeline = create_mode_pipeline(
        &gpu.device,
        &mellow_shader,
        &layout,
        RenderMode::Textured.entry_point(),
        Some(RenderMode::Textured),
        false,
        false,
    );
    let mut pipelines = Vec::with_capacity(RenderMode::ALL.len());
    let mut snapshot_pipelines = Vec::with_capacity(RenderMode::ALL.len());
    for mode in RenderMode::ALL {
        // 线框需要设备支持；不支持时自动退回填充模式
        let wireframe = mode.is_wireframe() && gpu.supports_wireframe;
        if mode.is_wireframe() && !gpu.supports_wireframe {
            log::warn!("设备不支持 POLYGON_MODE_LINE，线框模式将退化为填充模式");
        }
        let mode_layout = if mode == RenderMode::Textured {
            &layout
        } else {
            &unlit_layout
        };
        pipelines.push(create_mode_pipeline(
            &gpu.device,
            &shader,
            mode_layout,
            mode.entry_point(),
            Some(mode),
            wireframe,
            !wireframe,
        ));
        snapshot_pipelines.push(create_mode_pipeline(
            &gpu.device,
            &shader,
            mode_layout,
            mode.entry_point(),
            Some(mode),
            wireframe,
            false,
        ));
    }

    log::info!("已创建 {} 条实时与快照地形渲染管线", pipelines.len());

    ChunkPipelines {
        globals_layout,
        atlas_layout,
        cluster_layout,
        cascade_layout,
        shadow_layout,
        vegetation_layout,
        sky_pipeline,
        mellow_sky_pipeline,
        shadow_pipeline,
        vegetation_pipeline,
        mellow_vegetation_pipeline,
        classic_vegetation,
        classic,
        classic_snapshot,
        mellow_textured_pipeline,
        mellow_textured_snapshot_pipeline,
        water_depth_layout,
        water_pipeline,
        mellow_water_pipeline,
        translucent_pipeline,
        translucent_snapshot_pipeline,
        mellow_translucent_pipeline,
        mellow_translucent_snapshot_pipeline,
        classic_translucent,
        classic_translucent_snapshot,
        pipelines,
        snapshot_pipelines,
    }
}

fn create_mode_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    fragment: &str,
    mode: Option<RenderMode>,
    wireframe: bool,
    cull_backfaces: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(mode.map_or("water", |mode| mode.name())),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: if wireframe || !cull_backfaces {
                None
            } else {
                Some(wgpu::Face::Back)
            },
            unclipped_depth: false,
            polygon_mode: if wireframe {
                wgpu::PolygonMode::Line
            } else {
                wgpu::PolygonMode::Fill
            },
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(mode.is_some()),
            depth_compare: Some(if wireframe {
                wgpu::CompareFunction::LessEqual
            } else {
                wgpu::CompareFunction::Less
            }),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: scene_multisample(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: Some(if mode.is_some() {
                    wgpu::BlendState::REPLACE
                } else {
                    wgpu::BlendState::ALPHA_BLENDING
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
