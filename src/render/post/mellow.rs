//! Mellow 的游戏端资源。工位和游戏共用采样、合成、纹理尺寸与各级依赖。
use super::{GpuContext, SCENE_FORMAT, create_target, pass, pipeline};
use lighting_core::reference;
use wgpu::BindingResource::{Sampler, TextureView};

pub(super) struct Display {
    pipelines: Pipelines,
    targets: Targets,
}

struct Pipelines {
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
}

struct BloomPass {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    target: wgpu::TextureView,
}

struct Targets {
    bloom: Vec<BloomPass>,
    composite: wgpu::BindGroup,
    bytes: u64,
}

impl Display {
    pub(super) fn new(
        gpu: &GpuContext,
        scene: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) -> Self {
        let device = &gpu.device;
        let format = gpu.config.format;
        let source = reference::display_shader(format.is_srgb());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mellow-display"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipelines = Pipelines {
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
        let targets = pipelines.bind(device, scene, sampler, size);
        Self { pipelines, targets }
    }

    pub(super) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) {
        self.targets = self.pipelines.bind(device, scene, sampler, size);
    }

    pub(super) fn byte_size(&self) -> u64 {
        self.targets.bytes
    }

    pub(super) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        mut begin: Option<wgpu::RenderPassTimestampWrites<'_>>,
        end: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        for step in &self.targets.bloom {
            let mut render = pass(encoder, "mellow-bloom", &step.target, begin.take());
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
        sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) -> Targets {
        let group = |pipeline: &wgpu::RenderPipeline,
                     source: &wgpu::TextureView,
                     detail: Option<&wgpu::TextureView>| {
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: Sampler(sampler),
                },
            ];
            if let Some(view) = detail {
                entries.push(wgpu::BindGroupEntry {
                    binding: 2,
                    resource: TextureView(view),
                });
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mellow-inputs"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        let mut bloom: Vec<BloomPass> = Vec::new();
        let mut bytes = 0;
        let mut previous = scene.clone();
        for step in reference::bloom_steps(size) {
            let detail = step.detail.map(|level| &bloom[level].target);
            let pipeline = if detail.is_some() {
                &self.up
            } else {
                &self.down
            };
            let inputs = group(pipeline, &previous, detail);
            let [width, height] = step.size;
            previous = create_target(device, "mellow-bloom", width, height);
            bytes += u64::from(width) * u64::from(height) * 8;
            bloom.push(BloomPass {
                pipeline: pipeline.clone(),
                group: inputs,
                target: previous.clone(),
            });
        }
        let composite = group(&self.composite, scene, Some(&previous));
        Targets {
            bloom,
            composite,
            bytes,
        }
    }
}
