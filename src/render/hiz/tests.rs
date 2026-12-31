use super::*;

#[test]
#[ignore = "requires a compute-capable GPU adapter"]
fn gpu_depth_capture_returns_visibility_without_a_window() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let size = (65, 49);
    let depth = super::super::create_depth_view(&device, size.0, size.1);
    let mut hiz = HiZ::new(&device, &depth, size);
    let mut encoder = device.create_command_encoder(&Default::default());
    let camera = crate::camera::Camera::new(Vec3::ZERO, 0.0, 0.0);
    let projection = camera.projection(size.0 as f32 / size.1 as f32);
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(projection.project_point3(-Vec3::Z * 32.0).z),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    }));
    let start = Instant::now();
    assert!(hiz.prepare(start));
    hiz.capture(
        &mut encoder,
        projection,
        &camera,
        Vec3::ZERO,
        7,
        None,
        vec![
            (
                [[-8, -8, -80], [8, 8, -64]],
                Vec3::new(-8.0, -8.0, -80.0),
                Vec3::new(8.0, 8.0, -64.0),
            ),
            (
                [[-8, -8, -24], [8, 8, -8]],
                Vec3::new(-8.0, -8.0, -24.0),
                Vec3::new(8.0, 8.0, -8.0),
            ),
            (
                [[48, -8, -80], [64, 8, -64]],
                Vec3::new(48.0, -8.0, -80.0),
                Vec3::new(64.0, 8.0, -64.0),
            ),
        ],
    );
    // Even after the next deadline, an unfinished capture is never duplicated.
    assert!(hiz.next >= start + Duration::from_millis(500));
    assert!(!hiz.prepare(hiz.next));
    queue.submit([encoder.finish()]);
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let timeout = Instant::now() + Duration::from_secs(5);
    while hiz.pending.is_some() {
        assert!(Instant::now() < timeout);
        assert!(!hiz.prepare(hiz.next - Duration::from_millis(1)));
        std::thread::yield_now();
    }
    assert!(hiz.hidden().hides(&[[-8, -8, -80], [8, 8, -64]], 0.0));
    assert_eq!(hiz.hidden().hidden_count(), 1);
    assert!(hiz.prepare(hiz.next));
}
