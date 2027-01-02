//! Mellow 的游戏端资源。工位和游戏共用独立包 `mellow-core` 的光束、采样、合成、纹理尺寸与各级依赖。
use super::{GpuContext, SCENE_FORMAT, create_target, pass, pipeline};
use mellow_core::DisplayParams;
use wgpu::BindingResource::{Sampler, TextureView};

pub(super) struct Display {
    pipelines: Pipelines,
    params: wgpu::Buffer,
    targets: Targets,
}

struct Pipelines {
    shafts: wgpu::RenderPipeline,
    shaft_blur: wgpu::RenderPipeline,
    down_first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
}

struct Pass {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    target: wgpu::TextureView,
}

struct Targets {
    passes: Vec<Pass>,
    composite: wgpu::BindGroup,
    bytes: u64,
}

impl Display {
    pub(super) fn new(
        gpu: &GpuContext,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) -> Self {
        let device = &gpu.device;
        let format = gpu.config.format;
        let source =
            mellow_core::display_shader(format.is_srgb(), super::super::pipeline::scene_samples());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mellow-display"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mellow-display-params"),
            size: std::mem::size_of::<DisplayParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipelines = Pipelines {
            shafts: pipeline(
                device,
                "mellow-shafts",
                &module,
                "fs_shafts",
                None,
                SCENE_FORMAT,
            ),
            shaft_blur: pipeline(
                device,
                "mellow-shaft-blur",
                &module,
                "fs_shaft_blur",
                None,
                SCENE_FORMAT,
            ),
            down_first: pipeline(
                device,
                "mellow-down-first",
                &module,
                "fs_down_first",
                None,
                SCENE_FORMAT,
            ),
            down: pipeline(
                device,
                "mellow-down",
                &module,
                "fs_down",
                None,
                SCENE_FORMAT,
            ),
            up: pipeline(device, "mellow-up", &module, "fs_up", None, SCENE_FORMAT),
            composite: pipeline(
                device,
                "mellow-composite",
                &module,
                "fs_composite",
                None,
                format,
            ),
        };
        let targets = pipelines.bind(device, scene, depth, sampler, &params, size);
        Self {
            pipelines,
            params,
            targets,
        }
    }

    pub(super) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) {
        self.targets = self
            .pipelines
            .bind(device, scene, depth, sampler, &self.params, size);
    }

    pub(super) fn byte_size(&self) -> u64 {
        self.targets.bytes
    }

    pub(super) fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        params: &DisplayParams,
        mut begin: Option<wgpu::RenderPassTimestampWrites<'_>>,
        end: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(params));
        for step in &self.targets.passes {
            let mut render = pass(encoder, "mellow-pass", &step.target, begin.take());
            render.set_pipeline(&step.pipeline);
            render.set_bind_group(0, &step.group, &[]);
            render.draw(0..3, 0..1);
        }
        let mut render = pass(encoder, "mellow-composite", target, end);
        render.set_pipeline(&self.pipelines.composite);
        render.set_bind_group(0, &self.targets.composite, &[]);
        render.draw(0..3, 0..1);
    }
}

impl Pipelines {
    fn bind(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        params: &wgpu::Buffer,
        size: [u32; 2],
    ) -> Targets {
        let make_group = |pipeline: &wgpu::RenderPipeline, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mellow-inputs"),
                layout: &pipeline.get_bind_group_layout(0),
                entries,
            })
        };

        let [sw, sh] = mellow_core::shaft_size(size);
        let shaft_raw = create_target(device, "mellow-shaft-raw", sw, sh);
        let shaft_smooth = create_target(device, "mellow-shaft-smooth", sw, sh);
        let mut bytes = 2 * u64::from(sw) * u64::from(sh) * 8;
        let mut passes = Vec::with_capacity(7);

        let shafts_group = make_group(
            &self.shafts,
            &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: params.as_entire_binding(),
                },
            ],
        );
        passes.push(Pass {
            pipeline: self.shafts.clone(),
            group: shafts_group,
            target: shaft_raw.clone(),
        });

        let shaft_blur_group = make_group(
            &self.shaft_blur,
            &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: TextureView(&shaft_raw),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: Sampler(sampler),
                },
            ],
        );
        passes.push(Pass {
            pipeline: self.shaft_blur.clone(),
            group: shaft_blur_group,
            target: shaft_smooth.clone(),
        });

        let mut bloom_targets: Vec<wgpu::TextureView> = Vec::with_capacity(5);
        let mut previous = scene.clone();
        for (index, step) in mellow_core::bloom_steps(size).into_iter().enumerate() {
            let (pipeline, group) = if let Some(level) = step.detail {
                (
                    &self.up,
                    make_group(
                        &self.up,
                        &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: TextureView(&previous),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: Sampler(sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: TextureView(&bloom_targets[level]),
                            },
                        ],
                    ),
                )
            } else if index == 0 {
                (
                    &self.down_first,
                    make_group(
                        &self.down_first,
                        &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: TextureView(&previous),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: Sampler(sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: TextureView(&shaft_smooth),
                            },
                        ],
                    ),
                )
            } else {
                (
                    &self.down,
                    make_group(
                        &self.down,
                        &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: TextureView(&previous),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: Sampler(sampler),
                            },
                        ],
                    ),
                )
            };
            let [width, height] = step.size;
            previous = create_target(device, "mellow-bloom", width, height);
            bytes += u64::from(width) * u64::from(height) * 8;
            bloom_targets.push(previous.clone());
            passes.push(Pass {
                pipeline: pipeline.clone(),
                group,
                target: previous.clone(),
            });
        }

        let composite = make_group(
            &self.composite,
            &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: TextureView(&previous),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: TextureView(&shaft_smooth),
                },
            ],
        );
        Targets {
            passes,
            composite,
            bytes,
        }
    }
}
