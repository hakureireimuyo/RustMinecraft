use super::*;
use crate::{
    frame::render,
    layout::{Field, Layout},
    scene::{Scene, ray},
};

#[test]
fn occupancy_bit_planes_preserve_cell_classes_and_tile_boundaries() {
    let tiles = occupancy::pack(&[
        ([0, 0, 0], 1),
        ([3, 1, 3], 2),
        ([0, 2, 0], 4),
        ([3, 3, 3], 3),
        ([4, 0, 0], 3),
        ([111, 111, 111], 7),
    ]);
    let high = 1 << 31;
    assert_eq!(tiles[0], [1 | high, high, 0, 1 | high]);
    assert_eq!(tiles[1], [1, 0, 1, 0]);
    assert_eq!(tiles[2], [0; 4]);
    assert_eq!(*tiles.last().unwrap(), [0, 0, 0, high]);
    assert_eq!(tiles.len(), 28usize.pow(3));
}

#[test]
fn audit_checks_accounting_and_never_reports_savings_on_a_mismatch() {
    let mut a = Audit::default();
    assert!(a.report(0, 0).contains("n/a"));
    a.record(0, [1 | (2 << 8), 1, 12, 9], 4, 15).unwrap();
    assert_eq!((a.clear, a.blocked, a.fallback), (1, 2, 1));
    assert!(a.report(4, 15).contains("saved=12 (80.00%)"));
    assert!(a.record(1, [1, 0, 1, 0], 2, 2).is_err());
    assert!(a.record(1, [1, 0, 3, 1], 1, 2).is_err());
    assert!(a.record(1, [0, 1, 0, 126], 1, 2).is_err());
    a.record(3, [1, 256, 0, 1], 1, 2).unwrap();
    a.record(4, [256, 256, 0, 1], 1, 2).unwrap();
    assert!(
        a.validate()
            .unwrap_err()
            .contains("mismatches=2 first_pixel=3")
    );
}

#[test]
#[ignore = "requires a headless render adapter"]
fn corrupted_summary_fails_instead_of_changing_the_reference() {
    let gpu = Gpu::new(false).unwrap();
    let mut opts = Options::preset("walls");
    opts.size = [63, 36];
    opts.analysis = crate::frame::Analysis::Audit;
    let mut inputs = Inputs::build(&opts);
    inputs.volumes.summary.as_mut().unwrap().tiles.fill([0; 4]);
    let error = diagnose(&gpu, &inputs, &opts).unwrap_err();
    assert!(
        error.contains("--precheck audit") && error.contains("mismatches="),
        "{error}"
    );
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn hand_probes_cover_lamp_exclusion_slab_glass_and_cross_tile_holes() {
    let gpu = Gpu::new(false).unwrap();
    let (mut scene, _) = Scene::probes(Field::Local);
    let mut expected = vec![1, 2, 0, 0, 0, 0, 0, 1, 2];
    for y in 12..=17 {
        for z in 2..=7 {
            if (y, z) != (17, 7) {
                scene.cells.push(([4, y, z], 3));
            }
        }
    }
    scene.cells.push(([6, 9, 12], 3));
    scene.cells.push(([111; 3], 3));
    for (start, end, prediction) in [
        // The missing corner is outside the first box but inside the second.
        ([2.5, 12.5, 2.5], [7.5, 16.5, 7.5], 2),
        ([2.5, 12.5, 2.5], [7.5, 17.5, 7.5], 0),
        ([6.5, 9.5, 13.5], [6.5, 9.5, 10.5], 2),
        ([6.5, 9.5, 11.5], [6.5, 9.5, 12.5], 1),
        ([6.5, 9.5, 12.5], [6.5, 9.5, 13.5], 0),
        ([6.5, 9.5, 12.5], [6.5, 9.5, 12.5], 1),
        ([100.5, 111.5, 111.5], [111.5; 3], 1),
        ([-0.5; 3], [0.5; 3], 0),
        ([111.5; 3], [112.5; 3], 0),
        ([39.5; 3], [56.5; 3], 0),
        ([39.5; 3], [55.5; 3], 1),
    ] {
        scene.rays.push(ray(start, end));
        expected.push(prediction);
    }
    // Reuse the probe job's local volume slot for the independent summary.
    let source = occupancy::WGSL.to_owned()
        + r#"
struct Ray { start: vec4<f32>, lamp: vec4<f32> };
@group(0) @binding(1) var<storage, read> rays: array<Ray>;
@group(0) @binding(2) var<storage, read_write> output: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> local_occupancy: array<vec4<u32>>;
@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) i: vec3<u32>) {
    if i.x >= arrayLength(&rays) { return; }
    let r = rays[i.x];
    let p = predict_local(vec3<i32>(floor(r.start.xyz)), vec3<i32>(floor(r.lamp.xyz)), 112);
    output[i.x] = vec4<f32>(f32(p.outcome), f32(p.tile_reads), 0.0, 0.0);
}
"#;
    let module = render::shader(&gpu, &source).unwrap();
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
    let tiles = occupancy::pack(&scene.cells);
    let job = gpu.job(&pipeline, &scene, bytemuck::cast_slice(&tiles), false);
    let predictions = gpu.run(&job).unwrap();
    assert_eq!(predictions.last().unwrap()[1], MAX_TILES as f32);
    let dda = gpu
        .pipeline(Field::Local.packing(Layout::Linear), false, false)
        .unwrap();
    let reference = gpu
        .run(&gpu.job(&dda, &scene, &scene.pack(Layout::Linear), false))
        .unwrap();
    for (i, outcome) in expected.into_iter().enumerate() {
        assert_eq!(predictions[i][0], outcome as f32, "ray={i}");
        if outcome != 0 {
            let value = if outcome == 1 { 1. } else { 0. };
            assert_eq!(reference[i][..3], [value; 3], "ray={i}");
        }
    }
}
