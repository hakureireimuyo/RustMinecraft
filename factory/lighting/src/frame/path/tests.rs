use super::*;
use crate::{
    frame::{counters, render},
    layout::{Field, Layout, LocalLayout},
    scene::{Scene, ray},
    shader,
};

#[test]
fn packed_tiles_include_slabs_glass_and_partial_last_word() {
    for (edge, words) in [(2, 5488), (4, 686), (8, 86)] {
        let e = edge as usize;
        let n = SIDE_CELLS / e;
        let map = TileMap::build(
            edge,
            &[
                ([0; 3], 0),
                ([e, 0, 0], 1),
                ([2 * e - 1, 0, 0], 2),
                ([0, 0, e], 4),
                ([0, e, 0], 3),
                ([111; 3], 7),
            ],
        );
        assert_eq!(map.bits.len(), words);
        assert_eq!(map.bits.iter().map(|w| w.count_ones()).sum::<u32>(), 4);
        for key in [1, n, n * n, n.pow(3) - 1] {
            assert_ne!(map.bits[key / 32] & (1 << (key % 32)), 0);
        }
    }
}

#[test]
fn lengths_include_zero_and_open_tail_and_errors_are_local() {
    let lengths = [1 | 256, 1 | 256, 1 | 256, 1 | 256];
    let base = Counters {
        local: vec![[8, 8, 8, 109]],
        other: vec![[0, 0, 0, 1]],
        lengths: vec![lengths],
        audit: None,
    };
    let mut data = PathCounters {
        lengths: vec![[lengths[0] | 128, lengths[1], lengths[2], lengths[3]]],
        bands: [
            vec![[12, 4, 2, 6]],
            vec![[28, 7, 7, 28]],
            vec![[69, 18, 0, 0]],
        ],
    };
    let result = data.compare(&base, 4).unwrap();
    assert_eq!(
        (result.zero, result.total.rays, result.total.reads),
        (1, 8, 109)
    );
    assert_eq!(result.bands[2].rays, 3);
    assert_eq!((result.total.saved, result.total.queries), (34, 29));
    assert!(
        result
            .total
            .line("all")
            .contains("modeled_word_reads=104 (-4.59%)")
    );
    assert!(
        result.bands[2]
            .line("17+")
            .contains("modeled_word_reads=87 (+26.09%)")
    );
    assert!(Band::default().line("all").contains("saved/query=n/a"));
    for invalid in [[12, 1, 0, 0], [12, 4, 5, 0], [12, 4, 2, 12], [11, 4, 2, 6]] {
        data.bands[0][0] = invalid;
        assert!(data.compare(&base, 4).unwrap_err().contains("pixel=0"));
    }
    data.bands[0][0] = [12, 4, 2, 6];
    for flag in [128, 1, 32768] {
        data.lengths[0][0] ^= flag;
        assert!(data.compare(&base, 4).unwrap_err().contains("pixel=0"));
        data.lengths[0][0] ^= flag;
    }
}

#[test]
#[ignore = "requires a headless render adapter"]
fn layouts_have_identical_paths_and_corrupt_empty_bits_fail() {
    let gpu = Gpu::new(false).unwrap();
    let mut opts = Options::preset("walls");
    opts.size = [63, 36];
    opts.analysis = Analysis::Path(&[2]);
    let mut reference = None;
    for (layout, cache) in Layout::ALL
        .map(|layout| (LocalLayout::Column(layout), false))
        .into_iter()
        .chain([(LocalLayout::Cube, true)])
    {
        opts.local_layout = layout;
        opts.word_cache = cache;
        let inputs = Inputs::build(&opts);
        let baseline = counters(&gpu, &inputs, &opts).unwrap();
        let map = &inputs.volumes.path_tiles[0];
        let actual = map.measure(&gpu, &inputs, &opts, &baseline).unwrap();
        assert!(actual.total.saved > 0 && actual.total.saved < actual.total.reads);
        if layout == LocalLayout::Cube {
            let s = baseline.totals(cache).unwrap();
            assert_eq!(s.word_reads, actual.total.queries);
            assert!(s.word_reads < s.local_reads);
        }
        if let Some(expected) = &reference {
            assert_eq!(&actual, expected);
        } else {
            reference = Some(actual);
        }
        let corrupt = TileMap::build(2, &[]);
        let err = corrupt
            .measure(&gpu, &inputs, &opts, &baseline)
            .unwrap_err();
        assert!(
            err.contains("空区域内读到非空体素") && err.contains("pixel="),
            "{err}"
        );
    }
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn hand_counted_paths_stop_at_walls_and_exclude_the_source_cell() {
    use wgpu::BufferUsages as Usage;
    let gpu = Gpu::new(false).unwrap();
    let along = |x, y, end| ray([x, y, 0.5], [end, y, 0.5]);
    let scene = Scene {
        field: Field::Local,
        cells: vec![
            ([8, 8, 0], 3),
            ([8, 16, 0], 4),
            ([8, 24, 0], 1),
            ([8, 33, 1], 3),
            ([15, 40, 0], 3),
        ],
        rays: vec![
            along(0.5, 0.5, 16.5),
            along(0.5, 8.5, 31.5),
            along(0.5, 16.5, 16.5),
            along(0.5, 24.75, 16.5),
            along(0.5, 32.5, 16.5),
            along(0.5, 40.5, 15.5),
            along(15.5, 0.5, 0.5),
            ray([0.5, 64.5, 64.5], [32.5, 96.5, 96.5]),
            along(4.5, 0.5, 4.5),
            along(-1.5, 0.5, 8.5),
            along(8.5, 8.5, 16.5),
        ],
    };
    let mut source = shader::common(
        mc_lighting::layout::LOCAL_LAYOUT,
        Layout::Linear,
        false,
        shader::Probe::Path,
        false,
    );
    source.push_str(mc_lighting::LIGHT);
    source.push_str(include_str!("../../shaders/frame.wgsl"));
    source.push_str(
        r#"
struct Ray { start: vec4<f32>, lamp: vec4<f32> };
@group(0) @binding(6) var<storage, read> rays: array<Ray>;
@group(0) @binding(7) var<storage, read_write> result: array<vec4<u32>>;
@compute @workgroup_size(1)
fn probe_path(@builtin(global_invocation_id) id: vec3<u32>) {
    let r = rays[id.x];
    // A second identical ray must pay for its own first tile.
    for (var j = 0u; j < 2u; j++) {
        on_local_segment(vec3<i32>(floor(r.start.xyz)), vec3<i32>(floor(r.lamp.xyz)));
        on_local_trace(local_transmission(r.start.xyz, r.lamp.xyz));
    }
    result[id.x] = select(bands[0] + bands[1] + bands[2], vec4<u32>(0xffffffffu), bad_empty);
}
"#,
    );
    let module = render::shader(&gpu, &source).unwrap();
    let volume = render::buffer(&gpu, &scene.pack(Layout::Linear), Usage::STORAGE);
    let rays = render::buffer(&gpu, &scene.rays, Usage::STORAGE);
    let output = gpu.buffer(scene.rays.len() * 16, Usage::STORAGE);
    for &e in Analysis::EDGES {
        let map = TileMap::build(e, &scene.cells);
        let tiles = render::buffer(&gpu, &map.bits, Usage::STORAGE);
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some("probe_path"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("PATH_EDGE", e as f64)],
                    ..Default::default()
                },
                cache: None,
            });
        let entries =
            [(4, &volume), (5, &tiles), (6, &rays), (7, &output)].map(|(binding, buffer)| {
                wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                }
            });
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(scene.rays.len() as u32, 1, 1);
        }
        gpu.queue.submit([encoder.finish()]);
        let q = 16 / e;
        let partial = [16, q, q - 1, 16 - e];
        let expected = [
            [16, q, q, 16],
            [9, 8 / e + 1, 8 / e, 8],
            partial,
            partial,
            partial,
            [15, q, q - 1, 16 - e],
            [15, q, q, 15],
            [32, 32 / e, 32 / e, 32],
            [0; 4],
            [8, 8 / e, 8 / e, 8],
            [1, 1, 0, 0],
        ];
        let actual = gpu.read::<[u32; 4]>(&output).unwrap();
        assert_eq!(
            actual,
            expected.map(|counts| counts.map(|n| n * 2)),
            "edge={e}"
        );
    }
}
