//! 近景局部建网实验。用整页结果检查未重建段，也检查修改段内的索引顺序和顶点属性。

use super::*;
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::world::{MapKind, block::StateId, coords::SectionPos, terrain::TerrainConfig};
use mc_simulation::{Cell, Intent, ReadError};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// 外露面读法线方向一格，角点 AO 还会读同一外侧平面上的边和角。
/// 每轴的三个采样位置最多横跨两个段，取两端就能覆盖全部段号。
pub(crate) fn affected(
    cells: impl IntoIterator<Item = Cell>,
    height: usize,
) -> BTreeSet<SectionPos> {
    let mut sections = BTreeSet::new();
    for [x, y, z] in cells {
        for nx in [x.saturating_sub(1), x.saturating_add(1)] {
            for ny in [(y - 1).max(0), (y + 1).min(height as i32 - 1)] {
                for nz in [z.saturating_sub(1), z.saturating_add(1)] {
                    sections.insert(SectionPos::from_block(nx, ny, nz, height).unwrap());
                }
            }
        }
    }
    sections
}

pub(crate) fn build_band(input: &MeshSnapshot, first: SectionPos, last: SectionPos) -> MeshData {
    assert_eq!(input.pos, ChunkPos::new(first.x, first.z));
    assert_eq!(input.pos, ChunkPos::new(last.x, last.z));
    assert_eq!(input.step, 1);
    assert!(input.center_chunk.is_some());
    let start = first.origin()[1] as usize;
    let end = last.origin()[1] as usize + SECTION_HEIGHT;
    let range = YRange::new(start, end.min(input.height)).unwrap();
    let mesh = build_mesh_input(input, input.pos, true, input.origin, 1, range).unwrap();
    let counts = &mesh.section_counts[first.y as usize..=last.y as usize];
    assert_eq!(counts.iter().sum::<u32>() as usize, mesh.indices.len());
    mesh
}

pub(crate) fn scene(seed: u32, kind: MapKind, center: ChunkPos, detail: i32) -> World {
    let config = TerrainConfig::from_seed(seed).with_height(2048);
    let mut world = World::open_temporary(config, kind).unwrap();
    world.stream(
        center,
        detail,
        detail + 32,
        4096,
        4096,
        Instant::now() + Duration::from_secs(20),
    );
    world
}

fn cluster_origin(page: ChunkPos) -> [i32; 3] {
    let (x, z) = page.origin();
    let edge = RENDER_CLUSTER_BLOCKS as i32;
    [x.div_euclid(edge) * edge, 0, z.div_euclid(edge) * edge]
}

type Corners = Vec<([u16; 4], u32)>;

fn corners(mesh: &MeshData, indices: &[u32]) -> Corners {
    indices
        .iter()
        .map(|&i| {
            let v = mesh.vertices[i as usize];
            (v.pos, v.packed)
        })
        .collect()
}

// 对照覆盖每个已修改页和周围八页的全高度，独立于局部算法算出的段集合。
fn reference(world: &World, cells: &[Cell]) -> BTreeMap<SectionPos, Corners> {
    let mut pages = BTreeSet::new();
    for &[x, _, z] in cells {
        let page = ChunkPos::from_block(x, z);
        for dz in -1..=1 {
            for dx in -1..=1 {
                pages.insert((page.x + dx, page.z + dz));
            }
        }
    }
    let mut result = BTreeMap::new();
    for (x, z) in pages {
        let page = ChunkPos::new(x, z);
        assert!(world.chunk(page).is_some());
        let mesh = build_mesh(world, page, true, cluster_origin(page), 1).unwrap();
        let mut indices = mesh.indices.as_slice();
        for (layer, &count) in mesh.section_counts.iter().enumerate() {
            let (part, rest) = indices.split_at(count as usize);
            result.insert(SectionPos::new(x, layer as i32, z), corners(&mesh, part));
            indices = rest;
        }
        assert!(indices.is_empty());
    }
    result
}

fn check_edit(
    world: &mut World,
    cell: Cell,
    state: StateId,
    expected_cells: usize,
) -> BTreeSet<SectionPos> {
    let changes = mc_simulation::plan(Intent::Set { cell, state }, |[x, y, z]| {
        world.state_at(x, y, z).ok_or(ReadError::Unavailable)
    })
    .unwrap();
    let cells: Vec<_> = changes.iter().map(|change| change.cell).collect();
    assert_eq!(cells.len(), expected_cells, "{cell:?} {state:?}");
    let mut patched = reference(world, &cells);
    assert!(world.set_state(cell, state).unwrap());
    for change in changes {
        let [x, y, z] = change.cell;
        assert_eq!(world.state_at(x, y, z), Some(change.after));
    }

    let complete = reference(world, &cells);
    let changed = complete
        .keys()
        .copied()
        .filter(|key| patched[key] != complete[key])
        .collect();
    for section in affected(cells, world.height()) {
        let page = ChunkPos::new(section.x, section.z);
        let input = snapshot(world, page, cluster_origin(page), 1).unwrap();
        let mesh = build_band(&input, section, section);
        *patched.get_mut(&section).unwrap() = corners(&mesh, &mesh.indices);
    }
    for (key, expected) in complete {
        let actual = &patched[&key];
        assert!(
            actual == &expected,
            "edit {cell:?} {state:?}, {key:?}: {} vs {} corners, first mismatch {:?}",
            actual.len(),
            expected.len(),
            actual.iter().zip(&expected).position(|(a, b)| a != b)
        );
    }
    changed
}

#[test]
fn halo_clips_to_world_and_deduplicates_sparse_edits() {
    for (cell, count) in [
        ([8, 24, 8], 1),
        ([-1, 24, 8], 2),
        ([-1, 24, 0], 4),
        ([-1, 31, 0], 8),
        ([8, 0, 8], 1),
        ([8, 2047, 8], 1),
    ] {
        assert_eq!(affected([cell], 2048).len(), count);
    }
    let cells = [[-8, 24, 8], [-7, 25, 8], [56, 56, 56]];
    assert_eq!(
        affected(cells, 2048),
        BTreeSet::from([SectionPos::new(-1, 1, 0), SectionPos::new(3, 3, 3)])
    );
}

#[test]
fn corner_ao_changes_a_diagonal_section_across_three_boundaries() {
    let mut world = scene(42, MapKind::Superflat, ChunkPos::new(0, 0), 64);
    let stone = StateId::default_for(block::STONE).unwrap();
    check_edit(&mut world, [-1, 31, -1], stone, 1);
    let changed = check_edit(&mut world, [0, 32, 0], stone, 1);
    assert!(changed.contains(&SectionPos::new(-1, 1, -1)));
    assert_eq!(changed, check_edit(&mut world, [0, 32, 0], StateId::AIR, 1));
}

#[test]
fn full_result_matches_patches_for_models_materials_and_world_limits() {
    let mut world = scene(42, MapKind::Superflat, ChunkPos::new(0, 0), 64);
    let stone = StateId::default_for(block::STONE).unwrap();
    let door = StateId::from_command("door").unwrap();
    for (cell, state, count) in [
        ([2, 14, 2], stone, 1),
        ([2, 15, 2], door, 2),
        ([2, 15, 2], door.toggled().unwrap(), 1),
        ([2, 14, 2], StateId::AIR, 3),
        ([-1, 31, 3], StateId::from_command("bench").unwrap(), 2),
        ([0, 31, 3], StateId::AIR, 2),
        ([-1, 40, 8], stone, 1),
        (
            [0, 40, 8],
            StateId::from_key("torch[lit=true,mount=west]").unwrap(),
            1,
        ),
        ([-1, 40, 8], StateId::AIR, 2),
        ([8, 32, 8], StateId::stone_slab(true), 1),
        ([8, 32, 8], StateId::stone_slab(false), 1),
        ([8, 32, 8], StateId::from_command("glowstone").unwrap(), 1),
        (
            [8, 32, 8],
            StateId::from_key("glowstone[lit=false]").unwrap(),
            1,
        ),
        ([15, 24, 15], StateId::default_for(block::GLASS).unwrap(), 1),
        ([16, 24, 15], StateId::default_for(block::WATER).unwrap(), 1),
        ([15, 24, 15], StateId::AIR, 1),
        (
            [8, 24, 8],
            StateId::default_for(block::SHORT_GRASS).unwrap(),
            1,
        ),
        ([8, 0, 8], StateId::AIR, 1),
        ([8, 2047, 8], stone, 1),
    ] {
        check_edit(&mut world, cell, state, count);
    }
}

#[test]
fn natural_edits_match_full_neighborhood_on_first_write_and_removal() {
    for (seed, heights) in [(42, [425, 429, 455, 461]), (999, [120, 118, 119, 121])] {
        let mut world = scene(seed, MapKind::Natural, ChunkPos::new(2, 2), 96);
        for ((x, z), y) in [(24, 24), (56, 24), (56, 56), (63, 63)]
            .into_iter()
            .zip(heights)
        {
            let cell = [x, y, z];
            assert_eq!(world.block_at(x, y, z), block::AIR);
            assert_ne!(world.block_at(x, y - 1, z), block::AIR);
            for state in [StateId::default_for(block::STONE).unwrap(), StateId::AIR] {
                let changed = check_edit(&mut world, cell, state, 1);
                assert!(!changed.is_empty());
                if x == 63 {
                    assert_eq!(affected([cell], world.height()).len(), 4);
                    println!(
                        "CORNER,{seed},{state:?},changed={} {changed:?}",
                        changed.len()
                    );
                } else {
                    assert_eq!(changed, affected([cell], world.height()));
                }
            }
        }
    }
}

pub(crate) fn batch_cases() -> [(&'static str, Vec<Cell>); 2] {
    let row = (20..28).map(|x| [x, 520, 24]).collect();
    let column = (0..8)
        .map(|i| [24, 520 + SectionPos::SIZE * i, 24])
        .collect();
    [("row", row), ("column", column)]
}

#[test]
fn consecutive_layers_share_a_snapshot_without_changing_the_result() {
    for seed in [42, 999] {
        let mut world = scene(seed, MapKind::Natural, ChunkPos::new(1, 1), 64);
        for (case, cells) in batch_cases() {
            let sections = affected(cells.iter().copied(), world.height());
            let first = *sections.first().unwrap();
            let last = *sections.last().unwrap();
            let page = ChunkPos::new(first.x, first.z);
            let mut patched = reference(&world, &cells);
            for block in [block::STONE, block::AIR] {
                for &cell in &cells {
                    assert!(world.set_block(cell, block).unwrap());
                }
                let input = snapshot(&world, page, cluster_origin(page), 1).unwrap();
                let mesh = build_band(&input, first, last);
                let mut indices = mesh.indices.as_slice();
                for &pos in &sections {
                    let (part, rest) =
                        indices.split_at(mesh.section_counts[pos.y as usize] as usize);
                    *patched.get_mut(&pos).unwrap() = corners(&mesh, part);
                    indices = rest;
                }
                assert!(indices.is_empty());
                for (pos, expected) in reference(&world, &cells) {
                    assert!(patched[&pos] == expected, "{seed} {case} {block} {pos:?}");
                }
            }
        }
    }
}
