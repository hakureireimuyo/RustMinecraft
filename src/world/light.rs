//! 用工位的有界光场核对游戏网格能保留哪些光级采样点。
//! 求解器见 `crates/mc-voxel/src/light.rs`，游戏实际渲染按像素计算局部光。

use crate::world::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::world::surface::{SolidSpan, Surface, SurfaceChunk};
use crate::world::{Chunk, ChunkSlot, MapKind, TerrainConfig, World, block, mesher};
use mc_voxel::light::LightField;

#[test]
fn merged_floor_vertices_miss_the_light_around_a_central_torch() {
    let stone = SolidSpan {
        start: 0,
        end: 1,
        base: block::STONE,
        surface: Surface::Bare,
    };
    let torch = SolidSpan {
        start: 1,
        end: 2,
        base: block::TORCH,
        surface: Surface::Bare,
    };
    let mut surface = SurfaceChunk::new();
    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            if (x, z) == (8, 8) {
                surface.push_column(&[stone, torch]);
            } else {
                surface.push_column(&[stone]);
            }
        }
    }
    let pos = ChunkPos::new(0, 0);
    let mut world = World::with_map(TerrainConfig::from_seed(0), MapKind::Superflat);
    let chunk = Chunk::from_surface_ready(surface, world.height());
    world.chunks.insert(pos, ChunkSlot::Full(Box::new(chunk)));

    // The one-cell air border includes all four samples at each outer corner.
    let mut field = LightField::new([GENERATION_PAGE_X + 2, 3, GENERATION_PAGE_Z + 2]);
    field.solve([-1, 0, -1], |[x, y, z]| world.block_at(x, y, z));
    for (greedy, faces) in [(false, 256), (true, 1)] {
        let mesh = mesher::build_loaded_mesh_range(
            &world,
            pos,
            greedy,
            [0; 3],
            1,
            mesher::YRange::full(world.height()),
        )
        .unwrap();
        let top = mesh
            .vertices
            .iter()
            .filter(|v| !v.is_model_corner() && v.packed & 7 == 2 && v.pos[1] == 1);
        let mut vertices = 0;
        let mut has_lit_corner = false;
        for vertex in top {
            vertices += 1;
            let [x, _, z, _] = vertex.pos.map(i32::from);
            for dx in 0..=1 {
                for dz in 0..=1 {
                    has_lit_corner |= field.get([x + dx, 1, z + dz]).block > 0;
                }
            }
        }
        assert_eq!(vertices, 4 * faces);
        assert_eq!(has_lit_corner, !greedy);
    }
}
