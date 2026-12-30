//! HDR 鍚庡鐞嗭細娉涘厜銆佽兌鐗囨洸绾裤€丗XAA銆佽皟鑹层€佹殫瑙掍笌鎶栧姩銆?
//!
//! 鍦烘櫙鍏堢敾杩?`Rgba16Float`锛岄珮鍏夊彲浠ヨ秴杩?1.0锛涜繖閲岀粺涓€鏇濆厜鍚庡啀鍘嬬缉鍒版樉绀鸿寖鍥达紝
//! 閬垮厤鎶婄嚎鎬?HDR 鐩存帴鎴柇鍒?0..1 閫犳垚鐨勯珮鍏夌‖杈瑰拰杩滃鍦板舰銆屼竴鍧椾竴鍧椼€嶇殑瀵规瘮銆?
//!
//! 椤哄簭锛氫寒搴︽彁鍙栧埌 1/4 鍒嗚鲸鐜?鈫?鍒嗙楂樻柉妯＄硦 鈫?鍚堟垚鏃?FXAA + 璋冭壊 + 鏆楄銆?

use crate::render::pipeline::SCENE_FORMAT;

const BLOOM_DIVISOR: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostParams {
    /// x 鏇濆厜銆亂 娉涘厜寮哄害銆亃 楗卞拰搴︺€亀 瀵规瘮搴?
    a: [f32; 4],
    /// x 鏆楄銆亂 娉涘厜闃堝€笺€亃 鍏ㄥ垎杈ㄧ巼瀹姐€亀 鍏ㄥ垎杈ㄧ巼楂?
    b: [f32; 4],
    /// x 璋冭瘯鐩撮€氥€亂 鏃ョ収銆亃 娉涘厜瀹姐€亀 娉涘厜楂?
    c: [f32; 4],
    /// x 鎺ヨЕ閬斀寮哄害銆亂 閲囨牱鍗婂緞锛堟柟鍧楋級銆亃w 淇濈暀
    d: [f32; 4],
    /// 鍦烘櫙娣卞害閲嶅缓鐩告満鐩稿涓栫晫浣嶇疆銆?
    inv_view_proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurParams {
    /// xy = 涓€涓汗绱犵殑 UV 姝ラ暱
    step: [f32; 4],
}

struct Pipelines {
    bright_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
}

pub(crate) struct Post {
    pipelines: Pipelines,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    blur_h: wgpu::Buffer,
    blur_v: wgpu::Buffer,
    scene_view: wgpu::TextureView,
    bloom_views: [wgpu::TextureView; 2],
    bright_group: wgpu::BindGroup,
    composite_group: wgpu::BindGroup,
    blur_h_group: wgpu::BindGroup,
    blur_v_group: wgpu::BindGroup,
    size: (u32, u32),
    bloom_size: (u32, u32),
}

impl Post {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        size: (u32, u32),
        depth_view: &wgpu::TextureView,
    ) -> Self {
        let pipelines = create_pipelines(device, surface_format);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-params"),
            size: std::mem::size_of::<PostParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blur_buffer = |label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<BlurParams>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let blur_h = blur_buffer("post-blur-h");
        let blur_v = blur_buffer("post-blur-v");

        let placeholder = create_target(device, "post-placeholder", 1, 1);
        let placeholder_depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("post-placeholder-depth"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: super::pipeline::scene_samples(),
                dimension: wgpu::TextureDimension::D2,
                format: crate::render::pipeline::DEPTH_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let dummy_group = |layout: &wgpu::BindGroupLayout, params: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post-dummy"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&placeholder),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&placeholder),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&placeholder_depth),
                    },
                ],
            })
        };
        // 鍏堢敤鍗犱綅璧勬簮婊¤冻鏋勯€狅紱闅忓悗 rebuild 浼氭崲鎴愮湡瀹炲昂瀵搞€?
        let bright_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bright-dummy"),
            layout: &pipelines.bright_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&placeholder),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let composite_group = dummy_group(&pipelines.composite_layout, &params);
        let blur_dummy_group = |layout: &wgpu::BindGroupLayout, params: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post-blur-dummy"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&placeholder),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                ],
            })
        };
        let blur_h_group = blur_dummy_group(&pipelines.blur_layout, &blur_h);
        let blur_v_group = blur_dummy_group(&pipelines.blur_layout, &blur_v);

        let mut post = Self {
            pipelines,
            sampler,
            params,
            blur_h,
            blur_v,
            scene_view: placeholder.clone(),
            bloom_views: [placeholder.clone(), placeholder],
            bright_group,
            composite_group,
            blur_h_group,
            blur_v_group,
            size: (0, 0),
            bloom_size: (1, 1),
        };
        post.rebuild(device, queue, size, depth_view);
        post
    }

    /// 鍦烘櫙 HDR 鐩爣锛涘ぉ绌哄拰鍦板舰閮界敾鍒拌繖閲屻€?
    pub(crate) fn scene_view(&self) -> &wgpu::TextureView {
        &self.scene_view
    }

    pub(super) fn byte_size(&self) -> u64 {
        let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
        (pixels(self.size) + 2 * pixels(self.bloom_size)) * 8
    }

    pub(crate) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        depth_view: &wgpu::TextureView,
    ) {
        let width = size.0.max(1);
        let height = size.1.max(1);
        if self.size == (width, height) {
            return;
        }
        let scene = create_target(device, "scene-hdr", width, height);
        // Keep the source footprint at most 4x4 even for odd window sizes.
        let bloom_width = width.div_ceil(BLOOM_DIVISOR);
        let bloom_height = height.div_ceil(BLOOM_DIVISOR);
        let bloom_a = create_target(device, "bloom-a", bloom_width, bloom_height);
        let bloom_b = create_target(device, "bloom-b", bloom_width, bloom_height);

        let bright_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bright"),
            layout: &self.pipelines.bright_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
        let composite_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-composite"),
            layout: &self.pipelines.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&bloom_a),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
            ],
        });
        let blur_group = |label: &str, source: &wgpu::TextureView, params: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.pipelines.blur_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                ],
            })
        };
        let blur_h_group = blur_group("post-blur-h", &bloom_a, &self.blur_h);
        let blur_v_group = blur_group("post-blur-v", &bloom_b, &self.blur_v);
        queue.write_buffer(
            &self.blur_h,
            0,
            bytemuck::bytes_of(&BlurParams {
                step: [1.0 / bloom_width as f32, 0.0, 0.0, 0.0],
            }),
        );
        queue.write_buffer(
            &self.blur_v,
            0,
            bytemuck::bytes_of(&BlurParams {
                step: [0.0, 1.0 / bloom_height as f32, 0.0, 0.0],
            }),
        );

        self.scene_view = scene;
        self.bloom_views = [bloom_a, bloom_b];
        self.bright_group = bright_group;
        self.composite_group = composite_group;
        self.blur_h_group = blur_h_group;
        self.blur_v_group = blur_v_group;
        self.size = (width, height);
        self.bloom_size = (bloom_width, bloom_height);
    }

    /// 娉涘厜 鈫?鍚堟垚鍒颁氦鎹㈤摼銆俙debug` 涓虹湡鏃跺彧鍋氱洿閫氭嫹璐濓紝淇濇寔璋冭瘯瑙嗗浘鍘熷€笺€?
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        debug: bool,
        daylight: f32,
        inv_view_proj: [[f32; 4]; 4],
        begin_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
        end_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        // 鐢ㄥお闃抽珮搴﹂┍鍔ㄦ洕鍏夛紝杞姩闀滃ご鎴栫粡杩囨爲鑽椂淇濇寔绋冲畾銆?
        let exposure = 1.08 + 0.54 * (1.0 - daylight);
        let params = PostParams {
            a: [exposure, 0.14, 1.02, 1.0],
            b: [
                0.075,
                1.1,
                self.size.0 as f32,
                self.size.1 as f32,
            ],
            c: [
                if debug { 1.0 } else { 0.0 },
                daylight,
                self.bloom_size.0 as f32,
                self.bloom_size.1 as f32,
            ],
            d: [if debug { 0.0 } else { 2.8 }, 2.5, 0.0, 0.0],
            inv_view_proj,
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));

        if !debug {
            {
                let mut pass = pass(encoder, "bloom-bright", &self.bloom_views[0], begin_writes);
                pass.set_pipeline(&self.pipelines.bright);
                pass.set_bind_group(0, &self.bright_group, &[]);
                pass.draw(0..3, 0..1);
            }
            {
                let mut pass = pass(encoder, "bloom-blur-h", &self.bloom_views[1], None);
                pass.set_pipeline(&self.pipelines.blur);
                pass.set_bind_group(0, &self.blur_h_group, &[]);
                pass.draw(0..3, 0..1);
            }
            {
                let mut pass = pass(encoder, "bloom-blur-v", &self.bloom_views[0], None);
                pass.set_pipeline(&self.pipelines.blur);
                pass.set_bind_group(0, &self.blur_v_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        {
            let mut pass = pass(encoder, "post-composite", target, end_writes);
            pass.set_pipeline(&self.pipelines.composite);
            pass.set_bind_group(0, &self.composite_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'a>>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

pub(super) fn create_target(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn create_pipelines(device: &wgpu::Device, surface_format: wgpu::TextureFormat) -> Pipelines {
    let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("post-shader"),
        source: super::pipeline::scene_shader(&post_shader_source()),
    });
    let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("blur-shader"),
        source: wgpu::ShaderSource::Wgsl(super::lighting_core::BLUR.into()),
    });

    let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let sampler_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };
    let uniform_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let bright_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("post-bright-layout"),
        entries: &[texture_entry(0), sampler_entry(1), uniform_entry(2)],
    });
    let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("post-blur-layout"),
        entries: &[texture_entry(0), sampler_entry(1), uniform_entry(2)],
    });
    let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("post-composite-layout"),
        entries: &[
            texture_entry(0),
            sampler_entry(1),
            uniform_entry(2),
            texture_entry(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: super::pipeline::scene_samples() > 1,
                },
                count: None,
            },
        ],
    });

    let bright_pipeline_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-bright-pipeline-layout"),
            bind_group_layouts: &[Some(&bright_layout)],
            immediate_size: 0,
        });
    let blur_pipeline_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-blur-pipeline-layout"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
    let composite_pipeline_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-composite-pipeline-layout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });

    let pipeline = |label: &str,
                    module: &wgpu::ShaderModule,
                    entry: &str,
                    layout: &wgpu::PipelineLayout,
                    format: wgpu::TextureFormat| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_post"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(entry),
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
    };

    Pipelines {
        bright_layout,
        blur_layout,
        composite_layout,
        bright: pipeline(
            "post-bright-pipeline",
            &post_shader,
            "fs_bright",
            &bright_pipeline_layout,
            SCENE_FORMAT,
        ),
        blur: pipeline(
            "post-blur-pipeline",
            &blur_shader,
            "fs_blur",
            &blur_pipeline_layout,
            SCENE_FORMAT,
        ),
        composite: pipeline(
            "post-composite-pipeline",
            &post_shader,
            "fs_composite",
            &composite_pipeline_layout,
            surface_format,
        ),
    }
}

pub(super) fn post_shader_source() -> String {
    [
        include_str!("../../shaders/post.wgsl"),
        super::lighting_core::POST,
    ]
    .join("\n")
}
