//! 游戏验收：存档首次写入、玩法连锁修改和状态变体经世界适配器交给共享建网器。

use super::*;
use crate::world::{MapKind, block::StateId, coords::SectionPos, terrain::TerrainConfig};
use mesh::cluster::ClusterPos;
use simulation::{Cell, Intent, ReadError};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use mesh::update::{Band, affected};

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
        let mesh = build_mesh(world, page, true, ClusterPos::from_chunk(page).origin(), 1).unwrap();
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
    let changes = simulation::plan(Intent::Set { cell, state }, |[x, y, z]| {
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
        let input = snapshot(world, page, ClusterPos::from_chunk(page).origin(), 1).unwrap();
        let mesh = input.build_band(Band::single(section), true).unwrap();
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
                } else {
                    assert_eq!(changed, affected([cell], world.height()));
                }
            }
        }
    }
}
