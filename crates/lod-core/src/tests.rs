#[test]
fn distance_lod_uses_half_open_sections_on_all_axes() {
    use glam::Vec3;
    let center = super::section_eye;
    assert_eq!(center(Vec3::ZERO), center(Vec3::splat(15.999)));
    assert_eq!(
        center(Vec3::new(-0.01, 16., -16.)),
        Vec3::new(-8., 24., -8.)
    );
    assert_eq!(
        center(Vec3::new(-16.01, 15., 16.)),
        Vec3::new(-24., 8., 24.)
    );
}

use super::*;

#[test]
fn bands_tile_the_radius_and_double_the_step() {
    for (detail, distance) in [(16, 96), (16, 192), (8, 40), (2, 11), (32, 32)] {
        let layout = LodLayout::from_chunk_radii(detail, distance);
        let bands = layout.bands();
        assert!(!bands.is_empty());
        assert_eq!(bands[0].start_blocks, 0.0);
        assert_eq!(bands.last().unwrap().end_blocks, distance as f32 * 16.0);
        for pair in bands.windows(2) {
            assert_eq!(
                pair[0].end_blocks, pair[1].start_blocks,
                "interval gap at {detail}/{distance}"
            );
            assert_eq!(pair[1].step, (pair[0].step * 2).min(MAX_STEP));
        }
        for band in bands {
            assert!(band.start_blocks < band.end_blocks);
        }
        assert_eq!(layout.step_at_blocks(0.0), 1);
        assert_eq!(
            layout.step_at_blocks(layout.extent_blocks()),
            bands.last().unwrap().step
        );
    }
}

#[test]
fn default_chunk_and_block_radii_produce_the_same_layout_and_fog() {
    let from_chunks = LodLayout::from_chunk_radii(16, 96);
    let from_blocks = LodLayout::from_block_radii(256, 1536);
    assert_eq!(from_chunks, from_blocks);
    assert_eq!(from_chunks.extent_blocks(), 1536.0);
    assert_eq!(from_chunks.detail_blocks(), 256);
    assert_eq!(from_chunks.fog_blocks(), (1024.0, 1459.2));
    let height = 2048;
    assert!(from_chunks.zfar_blocks(height) > from_chunks.extent_blocks().hypot(height as f32));
    assert!(from_chunks.fog_blocks().1 < from_chunks.zfar_blocks(height));
    assert!(from_chunks.zfar_blocks(2048) > from_chunks.zfar_blocks(512));
    assert_eq!(
        (from_chunks.detail_chunks(), from_chunks.distance_chunks()),
        (16, 96)
    );
    assert_eq!(near_cluster_coverage_blocks(16 * 16), 208.0);
    assert_eq!(near_cluster_coverage_blocks(64 * 16), 976.0);
    assert_eq!(
        near_cluster_coverage_blocks(192 * 16),
        NEAR_CLUSTER_MAX_RADIUS_BLOCKS as f32
    );
}

#[test]
fn arbitrary_radii_keep_inner_bands_stable() {
    let short = LodLayout::from_chunk_radii(16, 40);
    let long = LodLayout::from_chunk_radii(16, 192);
    assert_eq!(short.bands()[0], long.bands()[0]);
    assert_eq!(short.bands()[1], long.bands()[1]);
    assert_eq!(short.step_at_blocks(39.0 * 16.0), 4);
    assert_eq!(long.step_at_blocks(39.0 * 16.0), 4);
    assert_eq!(long.step_at_blocks(100.0 * 16.0), 8);
    assert_eq!(long.step_at_blocks(192.0 * 16.0), 16);
    // 步长封顶后不再继续变粗。
    let extreme = LodLayout::from_chunk_radii(2, 192);
    assert_eq!(extreme.bands().last().unwrap().step, MAX_STEP);
    assert_eq!(extreme.step_at_blocks(180.0 * 16.0), MAX_STEP);
}

#[test]
fn hysteresis_holds_the_current_band_just_past_its_edge() {
    let layout = LodLayout::from_chunk_radii(16, 96);
    assert_eq!(layout.step_hysteretic_blocks(None, 33.0 * 16.0), 4);
    // 32..64 生成页是 step 4；从远处退回 33 时仍保留 4 的邻居档（step 2）一段时间。
    assert_eq!(layout.step_hysteretic_blocks(Some(2), 33.0 * 16.0), 2);
    assert_eq!(layout.step_hysteretic_blocks(Some(2), 41.0 * 16.0), 4);
    assert_eq!(layout.step_hysteretic_blocks(Some(4), 63.0 * 16.0), 4);
    assert_eq!(layout.step_hysteretic_blocks(Some(4), 73.0 * 16.0), 8);
}

#[test]
fn fog_fits_inside_the_far_plane() {
    for (detail, distance) in [(16, 96), (16, 192), (2, 192), (32, 32)] {
        let layout = LodLayout::from_chunk_radii(detail, distance);
        let (start, end) = layout.fog_blocks();
        assert!(start >= 0.0 && start < end, "fog {start}..{end}");
        assert!(end <= layout.extent_blocks());
        let height = 2048;
        assert!(layout.zfar_blocks(height) > layout.extent_blocks());
        assert!(end < layout.zfar_blocks(height));
    }
}

#[test]
fn cluster_distance_quantizes_to_four_page_rings_in_blocks() {
    assert_eq!(cluster_of_chunk(-1, 7), (-1, 1));
    assert_eq!(cluster_of_chunk(0, 0), (0, 0));
    assert_eq!(cluster_ring_distance_blocks((0, 0), (1, 0)), 64.0);
    assert_eq!(
        cluster_ring_distance_blocks((0, 0), (1, 1)),
        (64.0f32 * 64.0 * 2.0).sqrt()
    );
    assert_eq!(chunk_cluster_distance_blocks((0, 0), (7, 0)), 64.0);
    assert_eq!(chunk_cluster_distance_blocks((0, 0), (8, 0)), 128.0);
}

#[test]
fn tile_levels_follow_distance_bands_and_width_powers_of_two() {
    assert_eq!(tile_width_blocks(0), 32);
    assert_eq!(tile_width_blocks(4), 512);
    assert_eq!(tile_width_blocks(7), 4096);
    assert_eq!(tile_sample_step(0), 1);
    assert_eq!(tile_sample_step(4), 16);
    assert_eq!(tile_sample_step(7), 128);
    for (distance, level) in [
        (0.0, 0),
        (256.0, 0),
        (256.1, 1),
        (1024.0, 2),
        (4095.0, 4),
        (4096.0, 4),
        (8192.0, 5),
        (16384.0, 6),
        (32768.0, 7),
        (1_000_000.0, 7),
    ] {
        assert_eq!(
            tile_level_for_distance(distance),
            level,
            "distance={distance}"
        );
    }
    assert_eq!(tile_level_band(0), (0.0, 256.0));
    assert_eq!(tile_level_band(4), (2048.0, 4096.0));
    assert_eq!(tile_level_band(7), (16384.0, 32768.0));
}

#[test]
fn tile_level_hysteresis_holds_one_level_near_edges() {
    assert_eq!(tile_level_hysteretic(None, 300.0), 1);
    assert_eq!(tile_level_hysteretic(Some(0), 300.0), 0);
    assert_eq!(tile_level_hysteretic(Some(1), 280.0), 1);
    assert_eq!(tile_level_hysteretic(Some(1), 180.0), 0);
    assert_eq!(tile_level_hysteretic(Some(4), 4100.0), 4);
    assert_eq!(tile_level_hysteretic(Some(4), 4200.0), 5);
    assert_eq!(tile_level_hysteretic(Some(4), 4300.0), 5);
}

#[test]
fn projected_error_and_decision_use_pixel_thresholds() {
    let focal = focal_px(1080.0, 70.0f32.to_radians());
    assert!(focal > 600.0 && focal < 900.0);
    let error = projected_error_px(8.0, focal, 10_000.0, 0.5);
    assert!(error > 0.0 && error < TILE_MERGE_ERROR_PX);
    let close = projected_error_px(8.0, focal, 0.0, 0.5);
    assert!(close > TILE_REFINE_ERROR_PX);
    assert_eq!(tile_decision(2.1, true), TileDecision::Refine);
    assert_eq!(tile_decision(1.5, true), TileDecision::Keep);
    assert_eq!(tile_decision(0.9, true), TileDecision::Merge);
    assert_eq!(tile_decision(0.9, false), TileDecision::Keep);
}
