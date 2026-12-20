use std::path::PathBuf;
use std::time::Instant;

use crate::cli::Invocation;
use crate::gpu::{Gpu, HEADLESS_FORMAT};
use crate::space::{SpaceFrame, create};

pub struct CaptureReport {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub summary: String,
    pub total_ms: f64,
}

pub fn capture(invocation: &Invocation) -> Result<CaptureReport, String> {
    let started = Instant::now();
    let width = invocation.options.width;
    let height = invocation.options.height;
    let gpu = Gpu::headless()?;
    let mut space = create(invocation.kind, &gpu, HEADLESS_FORMAT, &invocation.options)?;
    space.resize(&gpu, width, height);
    let time_seconds = invocation
        .options
        .time_seconds
        .unwrap_or_else(|| invocation.kind.default_time());
    let frame = SpaceFrame {
        viewport: [width, height],
        camera: space.camera(),
        time_seconds,
        elapsed_seconds: 0.0,
    };
    space.update(&gpu, &frame);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("space-lab-capture-target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HEADLESS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space-lab-capture-encoder"),
        });
    space.render(&gpu, &mut encoder, &target, &frame)?;
    gpu.queue.submit(std::iter::once(encoder.finish()));
    let pixels = readback_rgba(&gpu, &texture, width, height)?;

    let path = invocation.output_path();
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("无法创建截图目录 {}: {err}", parent.display()))?;
    }
    let image = image::RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| "GPU 读回的像素长度与图像尺寸不一致".to_string())?;
    image
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|err| format!("无法写入 PNG {}: {err}", path.display()))?;
    Ok(CaptureReport {
        path,
        width,
        height,
        summary: space.summary(),
        total_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

fn readback_rgba(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let unpadded = width * 4;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("space-lab-capture-readback"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space-lab-readback-encoder"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit(std::iter::once(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|err| format!("等待 GPU 读回失败: {err}"))?;
    receiver
        .recv()
        .map_err(|_| "GPU 读回回调丢失".to_string())?
        .map_err(|err| format!("映射读回缓冲失败: {err}"))?;
    let data = slice
        .get_mapped_range()
        .map_err(|err| format!("读取映射缓冲失败: {err}"))?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = (row * padded) as usize;
        pixels.extend_from_slice(&data[start..start + unpadded as usize]);
    }
    drop(data);
    buffer.unmap();
    Ok(pixels)
}
