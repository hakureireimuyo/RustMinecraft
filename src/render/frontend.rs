//! 主界面独立渲染：不创建世界渲染器，直接在交换链上清屏并绘制 HUD。

use crate::gpu::GpuContext;
use crate::render::hud::Hud;
use crate::ui::frontend::{self, FrontendView};

pub fn render(gpu: &mut GpuContext, hud: &mut Hud, view: FrontendView<'_>) {
    render_hud(gpu, hud, |hud, size| frontend::draw(hud, size, view));
}

pub(crate) fn render_loading(
    gpu: &mut GpuContext,
    hud: &mut Hud,
    view: crate::ui::loading::LoadingView<'_>,
) -> bool {
    render_hud(gpu, hud, |hud, size| {
        crate::ui::loading::draw(hud, size, view)
    })
}

fn render_hud(
    gpu: &mut GpuContext,
    hud: &mut Hud,
    draw: impl FnOnce(&mut Hud, (u32, u32)),
) -> bool {
    let (width, height) = gpu.size();
    let surface = gpu.surface.as_ref().expect("主界面渲染需要窗口 surface");
    let frame = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame)
        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
        wgpu::CurrentSurfaceTexture::Outdated => {
            gpu.reconfigure();
            return false;
        }
        wgpu::CurrentSurfaceTexture::Lost => {
            log::warn!("surface lost");
            gpu.reconfigure();
            return false;
        }
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
            return false;
        }
        wgpu::CurrentSurfaceTexture::Validation => {
            log::error!("surface validation error");
            return false;
        }
    };
    let target = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frontend-encoder"),
        });

    hud.begin((width as f32, height as f32));
    draw(hud, (width, height));
    hud.finish(&gpu.device, &gpu.queue);

    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frontend-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(gpu.clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        hud.draw(&mut pass);
    }

    gpu.queue.submit(std::iter::once(encoder.finish()));
    gpu.queue.present(frame);
    true
}

#[cfg(test)]
mod tests;
