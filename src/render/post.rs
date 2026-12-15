//! HDR 后处理：泛光、胶片曲线、FXAA、调色、暗角与抖动。
//!
//! 场景先画进 `Rgba16Float`，高光可以超过 1.0；这里统一曝光后再压缩到显示范围，
//! 避免把线性 HDR 直接截断到 0..1 造成的高光硬边和远处地形「一块一块」的对比。
//!
//! 顺序：亮度提取到 1/4 分辨率 → 分离高斯模糊 → 合成时 FXAA + 调色 + 暗角。

use crate::render::pipeline::SCENE_FORMAT;

const BLOOM_DIVISOR: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostParams {
    /// x 曝光、y 泛光强度、z 饱和度、w 对比度
    a: [f32; 4],
    /// x 暗角、y 泛光阈值、z 全分辨率宽、w 全分辨率高
    b: [f32; 4],
    /// x 调试直通、y 日照、z 泛光宽、w 泛光高
    c: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurParams {
    /// xy = 一个纹素的 UV 步长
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
                ],
            })
        };
        // 先用占位资源满足构造；随后 rebuild 会换成真实尺寸。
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
        post.rebuild(device, queue, size);
        post
    }

    /// 场景 HDR 目标；天空和地形都画到这里。
    pub(crate) fn scene_view(&self) -> &wgpu::TextureView {
        &self.scene_view
    }

    pub(crate) fn rebuild(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32)) {
        let width = size.0.max(1);
        let height = size.1.max(1);
        if self.size == (width, height) {
            return;
        }
        let scene = create_target(device, "scene-hdr", width, height);
        let bloom_width = (width / BLOOM_DIVISOR).max(1);
        let bloom_height = (height / BLOOM_DIVISOR).max(1);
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

    /// 泛光 → 合成到交换链。`debug` 为真时只做直通拷贝，保持调试视图原值。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        debug: bool,
        daylight: f32,
        begin_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
        end_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        // 用太阳高度驱动曝光，转动镜头或经过树荫时保持稳定。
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

fn create_target(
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
        source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/post.wgsl").into()),
    });
    let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("blur-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/blur.wgsl").into()),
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
