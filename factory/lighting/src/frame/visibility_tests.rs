use super::*;
use crate::core::bins::{BINS, LIMIT, Light};
use crate::core::visibility::{BYTES, CAPACITY, Cache, Column};

fn lamp([x, y, z]: [i32; 3]) -> Light {
    Light {
        position_range: [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5, 14.],
        energy_radius: [1.; 4],
    }
}

fn flush(cache: &mut Cache, gpu: &mut [u32], budget: usize) -> usize {
    let mut baked = 0;
    cache.flush(budget, |offset, words| {
        gpu[offset..offset + words.len()].copy_from_slice(words);
        baked += usize::from(offset != 0);
    });
    baked
}

// Decode the GPU contract independently of the prefix sweep.
fn decision(gpu: &[u32], reference: usize, [x, y, z]: [i32; 3]) -> u32 {
    let slot = gpu[reference] as usize;
    if slot == 0 {
        return 0;
    }
    let row = (slot - 1) * 1024 + ((z + 15) * 32 + x + 15) as usize;
    let [clear, blocked] = gpu[BINS * LIMIT + 2 * row..][..2] else {
        unreachable!()
    };
    ((clear >> (y + 15)) & 1) | (((blocked >> (y + 15)) & 1) << 1)
}

#[test]
fn solid_cross_sections_exclude_endpoints_and_require_every_cell() {
    for axis in 0..3 {
        for sign in [-1, 1] {
            let mut cache = Cache::default();
            let mut gpu = vec![0; BYTES / 4];
            let mut page = [Column::default(); 256];
            let p = |d, u, v| {
                let mut offset = [d * sign, u, v];
                offset.rotate_right(axis);
                offset
            };
            let insert = |page: &mut [Column; 256], offset: [i32; 3], mask| {
                let [x, y, z] = offset.map(|i| (8 + i) as usize);
                page[z * 16 + x].include(48 + y, 49 + y, mask);
            };
            cache.reindex(&[lamp([56; 3])]);
            insert(&mut page, [0; 3], 3);
            for u in 0..=2 {
                for v in 0..=2 {
                    if (u, v) != (2, 2) {
                        insert(&mut page, p(2, u, v), 3);
                    }
                }
            }
            cache.replace_page(3, 3, &page);
            flush(&mut cache, &mut gpu, 1);
            assert_eq!(decision(&gpu, 0, [0; 3]), 1);
            assert_eq!(decision(&gpu, 0, p(1, 2, 2)), 1);
            assert_eq!(decision(&gpu, 0, p(2, 1, 2)), 0);
            assert_eq!(decision(&gpu, 0, p(3, 1, 2)), 2);
            assert_eq!(decision(&gpu, 0, p(3, 2, 2)), 0);
            for mask in [1, 2, 4, 7, 3] {
                let mut changed = page;
                insert(&mut changed, p(2, 2, 2), mask);
                cache.replace_page(3, 3, &changed);
                flush(&mut cache, &mut gpu, 1);
                assert_eq!(decision(&gpu, 0, p(3, 2, 2)), if mask == 3 { 2 } else { 0 });
            }
        }
    }
}

#[test]
fn dirty_slots_fall_back_immediately_and_reuse_unchanged_cells() {
    let mut cache = Cache::default();
    let mut gpu = vec![0; BYTES / 4];
    let a = lamp([47, 56, 55]);
    let b = lamp([89, 56, 55]);
    cache.reindex(&[a, a, b]);
    assert_eq!(flush(&mut cache, &mut gpu, 2), 2);
    assert_eq!(gpu[0], gpu[1]);
    assert_ne!(gpu[1], gpu[2]);
    assert_eq!(decision(&gpu, 0, [15, -15, 15]), 1);
    let mut page = [Column::default(); 256];
    page[7 * 16].include(56, 57, 3);
    cache.replace_page(3, 3, &page);
    flush(&mut cache, &mut gpu, 0);
    assert_eq!(&gpu[..2], &[0; 2]);
    assert_ne!(gpu[2], 0);
    assert_eq!(flush(&mut cache, &mut gpu, 1), 1);
    assert_eq!(decision(&gpu, 1, [2, 0, 0]), 2);
    cache.replace_page(3, 3, &page);
    cache.flush(1, |_, _| panic!("unchanged page caused an upload"));
    let mut moved = a;
    moved.position_range[0] += 0.3;
    moved.energy_radius[0] *= 2.;
    cache.reindex(&[b, moved]);
    assert_eq!(flush(&mut cache, &mut gpu, 2), 0);
    assert_eq!(decision(&gpu, 1, [2, 0, 0]), 2);
    cache.replace_page(3, 3, &[Column::default(); 256]);
    assert_eq!(flush(&mut cache, &mut gpu, 2), 1);
    assert_eq!(decision(&gpu, 1, [2, 0, 0]), 1);
}

#[test]
fn slot_pressure_never_drops_a_light_or_reuses_a_stale_result() {
    let mut cache = Cache::default();
    let mut gpu = vec![0; BYTES / 4];
    let mut lights: Vec<_> = (0..=CAPACITY as i32)
        .map(|i| lamp([16 + i % 16, 16 + i / 16, 16]))
        .collect();
    cache.reindex(&lights);
    assert_eq!(flush(&mut cache, &mut gpu, CAPACITY), CAPACITY);
    assert_eq!(gpu[CAPACITY], 0);
    assert!(gpu[..CAPACITY].iter().all(|slot| *slot != 0));
    lights[0].position_range[3] = -14.;
    cache.reindex(&lights);
    flush(&mut cache, &mut gpu, 0);
    assert_eq!((gpu[0], gpu[CAPACITY]), (0, 0));
    assert_eq!(flush(&mut cache, &mut gpu, 1), 1);
    assert_ne!(gpu[CAPACITY], 0);
}

#[test]
fn visibility_flag_replays_and_is_opt_in() {
    let opts = Options::parse(
        Command::Inspect,
        &["--visibility-cache".into(), "on".into()],
    )
    .unwrap();
    let args: Vec<_> = opts
        .replay()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    assert!(
        Options::parse(Command::Bench, &args)
            .unwrap()
            .visibility_cache
    );
    assert!(!Options::preset("walls").visibility_cache);
}
