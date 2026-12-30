use super::*;
use crate::{layout::LocalLayout, shader};

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn every_packed_slot_has_one_owner_and_local_pages_stay_contiguous() {
    for (field, side, bits, per_word) in [(Field::Local, 112, 4, 8), (Field::Sun, 80, 3, 10)] {
        let mut packings = Layout::ALL.map(|layout| field.packing(layout)).to_vec();
        if field == Field::Local {
            packings.push(Packing::Local(LocalLayout::Cube));
        }
        for packing in packings {
            let mut used = vec![0u32; field.words()];
            for y in 0..side {
                for z in 0..side {
                    for x in 0..side {
                        let (word, shift) = packing.address([x, y, z]);
                        if field == Field::Local {
                            assert_eq!(word / 3584, z / 16 * 7 + x / 16);
                            if packing != Packing::Local(LocalLayout::Cube) {
                                assert_eq!(shift as usize, y % 8 * 4);
                            }
                        }
                        assert_eq!(shift % bits, 0);
                        assert!(shift / bits < per_word);
                        let slot = 1 << (shift / bits);
                        assert_eq!(used[word] & slot, 0);
                        used[word] |= slot;
                    }
                }
            }
            assert!(used.iter().all(|&mask| mask == (1 << per_word) - 1));
        }
    }
}

#[test]
fn original_strides_and_known_morton_bits() {
    let local = |p| Field::Local.packing(Layout::Linear).address(p);
    assert_eq!(local([1, 0, 0]), (14, 0));
    assert_eq!(local([0, 0, 1]), (224, 0));
    assert_eq!(local([0, 7, 0]), (0, 28));
    assert_eq!(
        Field::Local.packing(Layout::Morton).address([1, 8, 1]),
        (7, 0)
    );
    assert_eq!(
        Field::Local.packing(Layout::Morton).address([2, 0, 0]),
        (8, 0)
    );
    assert_eq!(
        Field::Sun.packing(Layout::Morton).address([2, 1, 1]),
        (1, 12)
    );
    assert_eq!(
        Field::Sun.packing(Layout::Linear).address([0, 1, 0]),
        (640, 0)
    );
}

#[test]
fn cube_slots_and_page_edges_are_independent_of_the_column_encoding() {
    let cube = Packing::Local(LocalLayout::Cube);
    let cells = [
        ([0, 0, 0], 1),
        ([1, 0, 0], 2),
        ([0, 0, 1], 3),
        ([1, 0, 1], 4),
        ([0, 1, 0], 5),
        ([1, 1, 0], 6),
        ([0, 1, 1], 7),
        ([1, 1, 1], 8),
        ([15, 111, 15], 3),
        ([16, 0, 0], 2),
        ([0, 0, 16], 1),
        ([111; 3], 7),
    ];
    let packed = cube.pack(&cells);
    let data = &packed[Field::Local.data_start()..];
    assert_eq!(data[0], 0x87654321);
    assert_eq!(data[3583], 3 << 28);
    assert_eq!(data[3584], 2);
    assert_eq!(data[7 * 3584], 1);
    assert_eq!(data[Field::Local.words() - 1], 7 << 28);
    assert_eq!(cube.address([0, 2, 0]), (1, 0));
    assert_eq!(cube.address([2, 0, 0]), (56, 0));
    assert_eq!(cube.address([0, 0, 2]), (448, 0));
    assert_eq!(
        packed.len(),
        Field::Local.packing(Layout::Linear).pack(&cells).len()
    );
}

#[test]
fn shuffle_changes_lane_order_only() {
    let a = Scene::workload("walls");
    let b = Scene::workload("shuffled");
    assert_eq!(a.cells, b.cells);
    let mut ordered = bytemuck::cast_slice::<_, [u32; 8]>(&a.rays).to_vec();
    let mut shuffled = bytemuck::cast_slice::<_, [u32; 8]>(&b.rays).to_vec();
    assert_ne!(ordered, shuffled);
    ordered.sort_unstable();
    shuffled.sort_unstable();
    assert_eq!(ordered, shuffled);
}

#[test]
fn shader_variants_share_traversal_and_only_inspect_records_addresses() {
    for field in [Field::Local, Field::Sun] {
        for layout in Layout::ALL {
            for tracing in [true, false] {
                let wgsl = shader::source(field.packing(layout), false, tracing);
                assert_eq!(wgsl.contains("visits["), tracing);
                assert_eq!(wgsl.contains("@binding(5)"), tracing);
                assert!(!wgsl.contains("var<private> work:"));
                assert!(wgsl.contains("fn glass_transmission("));
                assert!(wgsl.contains("fn local_transmission("));
            }
        }
    }
}

#[test]
fn repeated_loads_share_a_line_but_count_again_on_the_next_step() {
    let mut log = vec![[0; 2]; 2 * shader::STRIDE];
    for row in log.chunks_mut(shader::STRIDE) {
        row[0][0] = 2;
        row[2] = [1 << 8, 0]; // Y+1 in the same vertical word
    }
    let report = |log: &[[u32; 2]]| trace::report(Field::Local, Layout::Linear, log, None, None);
    let text = report(&log).unwrap();
    assert!(text.contains("reads=4 distinct64/ray=1.000 grouped32/ray=1.000"));
    log[2][1] = 1;
    assert!(report(&log).unwrap_err().contains("ray=0 step=1"));
}

#[test]
fn reject_wrong_result_nonfinite_values_and_invalid_overrides() {
    let (scene, expected) = Scene::probes(Field::Local);
    for bad in [0., f32::NAN] {
        let mut actual = expected.clone();
        actual[0][0] = bad;
        assert!(
            compare(&scene, &actual, &expected, 0.)
                .unwrap_err()
                .contains("ray=0")
        );
    }
    for s in [
        "--ray 0",
        "--case walls --ray 4096",
        "--case unknown",
        "--case walls --without local-occlusion",
        "--case walls --precheck audit",
        "--case walls --path-tiles 4",
        "--case walls --compare words",
        "--case walls --word-cache on",
        "--samples 1",
    ] {
        assert!(parse(Mode::Inspect, &args(s)).is_err());
    }
    for s in ["--samples 0", "--samples 101", "--case", "--ray 0"] {
        assert!(parse(Mode::Bench, &args(s)).is_err());
    }
    assert!(crate::cli::run(&args("check --case walls")).is_err());
    assert!(
        crate::cli::run(&args("bench lighting --scene atrium"))
            .unwrap_err()
            .contains("lighting bench")
    );
    assert_eq!(percentiles(&mut [3., 1., 2.]), [2., 3., 3.]);
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn factory_dda_and_address_probes_match_on_all_workloads() {
    let checks = run(Mode::Check, &[]).unwrap();
    assert_eq!(checks.matches("per-ray transmission").count(), 6);
    let text = run(Mode::Inspect, &[]).unwrap();
    assert_eq!(text.matches("3 layouts identical").count(), CASES.len());
    assert_eq!(text.matches("distinct64/ray=").count(), CASES.len() * 3);
}

#[test]
#[ignore = "requires a headless compute adapter"]
fn word_cache_loads_the_first_word_and_changes_only_on_word_boundaries() {
    use crate::scene::ray;
    let gpu = Gpu::new(false).unwrap();
    let scene = Scene {
        field: Field::Local,
        cells: vec![([1, 0, 0], 3), ([16, 8, 0], 3)],
        rays: vec![
            ray([0.5; 3], [5.5, 0.5, 0.5]), // Second slot in word zero blocks.
            ray([0.5; 3], [0.5, 9.5, 0.5]),
            ray([0.5; 3], [0.5, 0.5, 8.5]),
            ray([14.5, 8.5, 0.5], [20.5, 8.5, 0.5]),
            ray([7.5; 3], [0.5; 3]), // Negative, simultaneous crossings.
            ray([0.5; 3], [0.5; 3]),
            ray([-2.5, 0.5, 0.5], [1.5, 0.5, 0.5]), // Outside, then stops before source.
        ],
    };
    let counts = [
        [2, 9, 8, 3, 7, 0, 1],
        [2, 2, 8, 3, 7, 0, 1],
        [2, 9, 8, 3, 7, 0, 1],
        [1, 5, 4, 2, 4, 0, 1],
    ];
    for ((label, layout, cache), expected) in WORD_VARIANTS.into_iter().zip(counts) {
        let packing = Packing::Local(layout);
        let pipeline = gpu.pipeline(packing, cache, true).unwrap();
        let job = gpu.job(&pipeline, &scene, &packing.pack(&scene.cells), true);
        let result = gpu.run(&job).unwrap();
        let log = gpu.trace(&job).unwrap();
        for (i, count) in expected.into_iter().enumerate() {
            assert_eq!(log[i * shader::STRIDE][0], count, "{label} ray={i}");
            let rgb = if matches!(i, 0 | 3) { 0. } else { 1. };
            assert_eq!(result[i][..3], [rgb; 3], "{label} ray={i}");
        }
    }
}
