use super::*;
use crate::ui::frontend::Frontend;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

/// 手工运行的界面验收截图：`cargo test --locked frontend_visual_smoke -- --ignored --nocapture`。
#[test]
#[ignore = "写出 captures/frontend-*.png，供人工检查布局"]
fn frontend_visual_smoke_capture() {
    std::fs::create_dir_all("captures").unwrap();
    let settings = crate::config::load_settings(crate::config::SETTINGS_FILE.as_ref());
    let mut frontend = Frontend::new();
    capture_hud("loading", |hud, size| {
        crate::ui::loading::draw(
            hud,
            size,
            crate::ui::loading::LoadingView {
                title: "MOUNTAINS",
                status: "LOADING DISTANT TERRAIN",
                progress: 0.78,
                elapsed: 6.4,
            },
        );
    });
    capture("title", &mut frontend, &settings);

    // 640×360 虚拟画布在 1280×720 下放大 2 倍，菜单栏中心依次是 (292,17)、(371,17)、(450,17)。
    for (name, x) in [("create", 292.0), ("load", 371.0), ("settings", 450.0)] {
        frontend.on_click((WIDTH, HEIGHT), (x * 2.0, 17.0 * 2.0));
        capture(name, &mut frontend, &settings);
        if name == "create" {
            frontend.on_click((WIDTH, HEIGHT), (1068., 190.));
            capture("superflat", &mut frontend, &settings);
        }
    }
    let mut mellow = settings;
    mellow.select_lighting(crate::settings::Lighting::Mellow);
    capture_hud("lighting", |hud, size| {
        frontend::draw(
            hud,
            size,
            FrontendView {
                state: &mut frontend,
                settings: &mellow,
                cursor: None,
                lighting_open: true,
            },
        );
    });
}

fn capture(name: &str, frontend: &mut Frontend, settings: &crate::settings::Settings) {
    capture_hud(name, |hud, size| {
        frontend::draw(
            hud,
            size,
            FrontendView {
                state: frontend,
                settings,
                cursor: None,
                lighting_open: false,
            },
        );
    });
}

fn capture_hud(name: &str, draw: impl FnOnce(&mut Hud, (u32, u32))) {
    let gpu = GpuContext::headless(WIDTH, HEIGHT);
    let mut hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("frontend-smoke-target"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: gpu.config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    hud.begin((WIDTH as f32, HEIGHT as f32));
    draw(&mut hud, (WIDTH, HEIGHT));
    hud.finish(&gpu.device, &gpu.queue);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frontend-smoke-encoder"),
        });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frontend-smoke-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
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

    let unpadded = WIDTH * 4;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("frontend-smoke-readback"),
        size: u64::from(padded) * u64::from(HEIGHT),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(HEIGHT),
            },
        },
        wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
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
        .unwrap();
    receiver.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for row in 0..HEIGHT {
        let start = (row * padded) as usize;
        pixels.extend_from_slice(&data[start..start + unpadded as usize]);
    }
    drop(data);
    buffer.unmap();
    let path = format!("captures/frontend-{name}.png");
    image::save_buffer(
        &path,
        &pixels,
        WIDTH,
        HEIGHT,
        image::ExtendedColorType::Rgba8,
    )
    .unwrap();
    println!("wrote {path}");
}
