use super::*;
use mc_content::block;

#[test]
fn bitmask_handles_word_boundaries_full_and_empty_columns() {
    let mut mask = BitMask::new(130).unwrap();
    assert!(mask.is_empty());
    assert_eq!(mask.count_ones(), 0);
    assert_eq!(mask.count_below(0), 0);
    for layer in [0usize, 63, 64, 127] {
        mask.set(layer).unwrap();
    }
    assert_eq!(mask.count_ones(), 4);
    assert_eq!(mask.count_below(0), 0);
    assert_eq!(mask.count_below(63), 1);
    assert_eq!(mask.count_below(64), 2);
    assert_eq!(mask.count_below(65), 3);
    assert_eq!(mask.count_below(127), 3);
    assert_eq!(mask.count_below(128), 4);
    assert_eq!(mask.count_below(130), 4);
    assert!(mask.get(63).unwrap());
    assert!(mask.get(64).unwrap());
    assert!(!mask.get(62).unwrap());
    assert_eq!(
        mask.get(130),
        Err(ChunkError::InvalidLayer {
            layer: 130,
            layers: 130
        })
    );
    assert_eq!(
        mask.set(130),
        Err(ChunkError::InvalidLayer {
            layer: 130,
            layers: 130
        })
    );

    mask.clear(64).unwrap();
    assert!(!mask.get(64).unwrap());
    assert_eq!(mask.count_ones(), 3);

    let mut full = BitMask::new(130).unwrap();
    full.fill_all();
    assert_eq!(full.count_ones(), 130);
    assert!(
        full.get(0).unwrap()
            && full.get(63).unwrap()
            && full.get(64).unwrap()
            && full.get(129).unwrap()
    );
    assert_eq!(full.count_below(64), 64);
    assert_eq!(full.count_below(130), 130);
    assert_eq!(BitMask::new(0), Err(ChunkError::InvalidMaskWidth(0)));
}

#[test]
fn cube_blocks_validate_lengths_and_indexes_and_uniform_has_zero_allocation() {
    let uniform = CubeBlocks::uniform(block::STONE);
    assert_eq!(uniform.byte_size(), 0);
    assert_eq!(uniform.get(16, [0, 0, 0]), Ok(block::STONE));
    assert_eq!(
        uniform.get(16, [16, 0, 0]),
        Err(ChunkError::IndexOutOfRange)
    );
    assert!(uniform.get(16, [15, 15, 15]).is_ok());

    let mut dense = vec![block::StateId::AIR; 16 * 16 * 16];
    dense[15] = block::StateId::default_for(block::GRASS).unwrap();
    let dense = CubeBlocks::dense(16, dense.into_boxed_slice()).unwrap();
    assert_eq!(dense.byte_size(), 16 * 16 * 16 * 2);
    assert_eq!(dense.get(16, [15, 0, 0]), Ok(block::GRASS));
    assert_eq!(dense.get(16, [7, 8, 9]), Ok(block::AIR));
    assert!(matches!(dense, CubeBlocks::Dense(_)));

    let too_short = CubeBlocks::Dense(vec![block::StateId::AIR; 10].into_boxed_slice());
    assert_eq!(
        too_short.validate(16),
        Err(ChunkError::InvalidDenseLength {
            expected: 4096,
            actual: 10
        })
    );
    assert_eq!(
        CubeBlocks::dense(0, Box::new([])),
        Err(ChunkError::InvalidSide(0))
    );

    let uniform_built = CubeBlocks::from_fn(4, |_| block::STONE).unwrap();
    assert_eq!(uniform_built, CubeBlocks::uniform(block::STONE));
    let mixed = CubeBlocks::from_fn(
        4,
        |[x, _, _]| if x == 0 { block::AIR } else { block::STONE },
    )
    .unwrap();
    assert!(matches!(mixed, CubeBlocks::Dense(_)));
    assert_eq!(mixed.get(4, [0, 0, 0]), Ok(block::AIR));
    assert_eq!(mixed.get(4, [3, 3, 3]), Ok(block::STONE));
}

#[test]
fn section_column_tracks_known_occupied_and_materialized_states() {
    let mut column = SectionColumn::new(16, 130).unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Unknown));
    assert_eq!(column.get(63, [0, 0, 0]), None);
    assert_eq!(
        column.materialize(63, CubeBlocks::uniform(block::STONE)),
        Err(ChunkError::UnknownLayer(63))
    );

    column.set_known(2, true).unwrap();
    column.set_known(63, true).unwrap();
    column.set_known(64, true).unwrap();
    column.set_known(65, false).unwrap();
    assert_eq!(column.state(65), Ok(LayerState::Empty));
    assert_eq!(column.get(65, [0, 0, 0]), Some(block::AIR));
    assert_eq!(
        column.materialize(65, CubeBlocks::uniform(block::STONE)),
        Err(ChunkError::EmptyLayer(65))
    );
    assert_eq!(column.get(63, [0, 0, 0]), None, "非空未物化层应回查精确列");

    column
        .materialize(2, CubeBlocks::uniform(block::DIRT))
        .unwrap();
    column
        .materialize(64, CubeBlocks::uniform(block::GRASS))
        .unwrap();
    column
        .materialize(63, CubeBlocks::uniform(block::STONE))
        .unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Materialized));
    assert_eq!(column.materialized_count(), 3);
    assert_eq!(column.get(2, [1, 2, 3]), Some(block::DIRT));
    assert_eq!(column.get(63, [1, 2, 3]), Some(block::STONE));
    assert_eq!(column.get(64, [1, 2, 3]), Some(block::GRASS));
    assert_eq!(
        column.materialize(2, CubeBlocks::uniform(block::AIR)),
        Err(ChunkError::EmptyLayer(2))
    );
    let dense_air = CubeBlocks::dense(16, vec![StateId::AIR; 4096].into_boxed_slice()).unwrap();
    assert_eq!(
        column.materialize(2, dense_air),
        Err(ChunkError::EmptyLayer(2))
    );
    assert_eq!(column.get(2, [0; 3]), Some(block::DIRT));

    // 替换已物化层，不改变其他层的紧凑下标。
    column
        .materialize(63, CubeBlocks::uniform(block::OAK_LEAVES))
        .unwrap();
    assert_eq!(column.get(63, [1, 2, 3]), Some(block::OAK_LEAVES));
    assert_eq!(column.get(2, [1, 2, 3]), Some(block::DIRT));
    assert_eq!(column.get(64, [1, 2, 3]), Some(block::GRASS));

    // 清除已知状态同时清除 occupied 和立方块，维持 occupied ⊆ known。
    column.clear_known(63).unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Unknown));
    assert_eq!(column.cube(63), None);
    assert_eq!(column.get(63, [0, 0, 0]), None);
    assert_eq!(column.known_count(), 3);

    column.set_known(64, false).unwrap();
    assert_eq!(column.state(64), Ok(LayerState::Empty));
    assert_eq!(column.cube(64), None);
    assert_eq!(column.occupied_count(), 1);
    assert_eq!(column.materialized_count(), 1);
}

#[test]
fn exact_writes_expand_only_on_change_and_compact_after_the_batch() {
    let lower = StateId::stone_slab(false);
    let upper = StateId::stone_slab(true);
    let mut cube = CubeBlocks::Uniform(lower);
    let pos = [1, 2, 3];
    assert_eq!(cube.set_state(4, pos, lower), Ok(false));
    assert_eq!(cube.byte_size(), 0);
    assert_eq!(cube.set_state(4, pos, upper), Ok(true));
    assert_eq!(cube.set_state(4, pos, upper), Ok(false));
    cube.compact();
    let CubeBlocks::Dense(data) = &cube else {
        panic!("distinct variants must not collapse to their common block");
    };
    assert_eq!(data[(2 * 4 + 3) * 4 + 1], upper);
    assert_eq!(data.iter().filter(|&&id| id == lower).count(), 63);
    assert_eq!(cube.state(4, pos), Ok(upper));
    assert_eq!(cube.set_state(4, pos, lower), Ok(true));
    cube.compact();
    assert_eq!(cube, CubeBlocks::Uniform(lower));
}

#[test]
fn invalid_writes_leave_the_original_storage_untouched() {
    let mut cube = CubeBlocks::Uniform(StateId::AIR);
    let state = StateId::stone_slab(true);
    for local in [[4, 0, 0], [0, 4, 0], [0, 0, 4]] {
        assert_eq!(
            cube.set_state(4, local, state),
            Err(ChunkError::IndexOutOfRange)
        );
    }
    for side in [0, usize::MAX] {
        assert_eq!(
            cube.set_state(side, [0; 3], state),
            Err(ChunkError::InvalidSide(side))
        );
    }
    assert_eq!(cube, CubeBlocks::Uniform(StateId::AIR));

    let mut dense = CubeBlocks::dense(2, vec![state; 8].into_boxed_slice()).unwrap();
    let before = dense.clone();
    assert_eq!(
        dense.set_state(3, [0; 3], StateId::AIR),
        Err(ChunkError::InvalidDenseLength {
            expected: 27,
            actual: 8
        })
    );
    assert_eq!(dense, before);
}

#[test]
fn variant_updates_cannot_write_through_a_gap_or_change_occupancy() {
    let mut column = SectionColumn::new(4, 66).unwrap();
    let lower = StateId::stone_slab(false);
    let upper = StateId::stone_slab(true);
    let local = [3, 2, 1];
    column.set_known(62, false).unwrap();
    column.set_known(63, true).unwrap();
    column.set_known(64, true).unwrap();
    column.materialize(64, CubeBlocks::Uniform(lower)).unwrap();
    for (layer, error) in [
        (61, ChunkError::UnknownLayer(61)),
        (62, ChunkError::EmptyLayer(62)),
        (63, ChunkError::UnmaterializedLayer(63)),
        (
            66,
            ChunkError::InvalidLayer {
                layer: 66,
                layers: 66,
            },
        ),
    ] {
        assert_eq!(column.set_variant(layer, local, upper), Err(error));
    }
    assert_eq!(column.voxel_state(62, [4, 0, 0]), None);
    assert_eq!(column.voxel_state(62, local), Some(StateId::AIR));
    assert_eq!(column.voxel_state(63, local), None);
    assert_eq!(column.voxel_state(64, local), Some(lower));
    assert!(matches!(
        column.set_variant(64, local, StateId::AIR),
        Err(ChunkError::BlockMismatch { .. })
    ));
    assert_eq!(column.cube_bytes(), 0);
    assert_eq!(column.set_variant(64, local, upper), Ok(true));
    assert_eq!(column.voxel_state(64, local), Some(upper));
    assert_eq!(column.voxel_state(64, [0; 3]), Some(lower));
    assert_eq!(column.materialized_count(), 1);
}
