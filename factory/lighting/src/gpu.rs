//! Headless device, readback and ray probes. Compilation and readback are outside timestamps.

use std::{sync::mpsc, time::Duration};

use pollster::block_on;
use wgpu::{BufferUsages as Usage, util::DeviceExt};

use super::{
    layout::{Field, Packing},
    scene::Scene,
    shader,
};

pub(super) struct Gpu {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub description: String,
}

pub(super) struct Job {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    groups: u32,
    output: wgpu::Buffer,
    trace: Option<wgpu::Buffer>,
}

impl Gpu {
    pub fn new(timing: bool) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("光照工位需要计算适配器，可用软件 Vulkan 做正确性检查：{e}"))?;
        let info = adapter.get_info();
        let mut description = format!(
            "{} {:?} {:?} {} {}",
            info.name, info.device_type, info.backend, info.driver, info.driver_info
        );
        if info.device_type == wgpu::DeviceType::Cpu {
            description.push_str(" [软件适配器，不代表显卡性能]");
        }
        let required_features = if timing {
            wgpu::Features::TIMESTAMP_QUERY
        } else {
            wgpu::Features::empty()
        };
        if !adapter.features().contains(required_features) {
            return Err(format!(
                "{description} 不支持时间戳；请改用 lighting inspect，不用回读耗时冒充 GPU 计时"
            ));
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
            ..Default::default()
        }))
        .map_err(|e| format!("创建光照工位设备失败：{e}"))?;
        Ok(Self {
            device,
            queue,
            description,
        })
    }

    pub fn pipeline(
        &self,
        packing: Packing,
        cache: bool,
        trace: bool,
    ) -> Result<wgpu::ComputePipeline, String> {
        let source = shader::source(packing, cache, trace);
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("lighting-factory"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("lighting-probe"),
                layout: None,
                module: &module,
                entry_point: Some("probe"),
                compilation_options: Default::default(),
                cache: None,
            });
        if let Some(error) = block_on(scope.pop()) {
            return Err(format!("{packing:?} cache={cache} 着色器校验失败: {error}"));
        }
        Ok(pipeline)
    }

    pub(super) fn buffer(&self, size: usize, usage: Usage) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size as u64,
            usage: usage | Usage::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    pub fn job(
        &self,
        pipeline: &wgpu::ComputePipeline,
        scene: &Scene,
        data: &[u32],
        trace: bool,
    ) -> Job {
        let input = |contents| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents,
                    usage: Usage::STORAGE,
                })
        };
        let rays = input(bytemuck::cast_slice(&scene.rays));
        let volume = input(bytemuck::cast_slice(data));
        let count = scene.rays.len();
        let output = self.buffer(count * 16, Usage::STORAGE);
        let trace = trace.then(|| self.buffer(count * shader::STRIDE * 8, Usage::STORAGE));
        let slot = if scene.field == Field::Sun { 3 } else { 4 };
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 1,
                resource: rays.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: output.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: slot,
                resource: volume.as_entire_binding(),
            },
        ];
        if let Some(log) = &trace {
            entries.push(wgpu::BindGroupEntry {
                binding: 5,
                resource: log.as_entire_binding(),
            });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Job {
            pipeline: pipeline.clone(),
            group,
            groups: (count as u32).div_ceil(64),
            output,
            trace,
        }
    }

    pub(super) fn read<T: bytemuck::Pod>(&self, buffer: &wgpu::Buffer) -> Result<Vec<T>, String> {
        let (tx, rx) = mpsc::channel();
        wgpu::util::DownloadBuffer::read_buffer(
            &self.device,
            &self.queue,
            &buffer.slice(..),
            move |r| {
                let _ = tx.send(r);
            },
        );
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(30)),
            })
            .map_err(|e| format!("光照工位等待计算失败：{e}"))?;
        let bytes = rx
            .recv()
            .map_err(|_| "读回回调丢失")?
            .map_err(|e| e.to_string())?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }

    pub fn run(&self, job: &Job) -> Result<Vec<[f32; 4]>, String> {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        job.dispatch(&mut encoder, None);
        self.queue.submit([encoder.finish()]);
        self.read(&job.output)
    }

    pub fn trace(&self, job: &Job) -> Result<Vec<[u32; 2]>, String> {
        self.read(job.trace.as_ref().ok_or("未启用访存探针")?)
    }

    pub fn measure(&self, job: &Job, samples: u32) -> Result<Vec<f64>, String> {
        debug_assert!(job.trace.is_none());
        let count = 2 * samples;
        let queries = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count,
        });
        let times = self.buffer(count as usize * 8, Usage::QUERY_RESOLVE);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        job.dispatch(&mut encoder, None);
        for i in 0..samples {
            job.dispatch(
                &mut encoder,
                Some(wgpu::ComputePassTimestampWrites {
                    query_set: &queries,
                    beginning_of_pass_write_index: Some(2 * i),
                    end_of_pass_write_index: Some(2 * i + 1),
                }),
            );
        }
        encoder.resolve_query_set(&queries, 0..count, &times, 0);
        self.queue.submit([encoder.finish()]);
        let period = f64::from(self.queue.get_timestamp_period());
        self.read::<[u64; 2]>(&times)?
            .into_iter()
            .map(|[start, end]| {
                let ns = end.wrapping_sub(start) as f64 * period;
                if ns <= 0. || !ns.is_finite() {
                    return Err("时间戳分辨率不足，无法比较耗时".into());
                }
                Ok(ns / 1e3)
            })
            .collect()
    }
}

impl Job {
    fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("lighting-dda"),
            timestamp_writes,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(self.groups, 1, 1);
    }
}
