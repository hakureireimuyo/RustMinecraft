//! 太阳深度只依赖本瓦片的实体列、近景接管情况和植被，不查询相邻远景瓦片。

use super::{
    GRID, NearMask, TILE_SAMPLE_CELLS as N, TOP_FACE, TerrainJoin, TileMesh, TileSummary, block,
    dominant_material,
};

pub(crate) fn build_shadow_mesh(
    summary: &TileSummary,
    mask: &NearMask,
    joins: &[TerrainJoin],
) -> TileMesh {
    let mut mesh = TileMesh::empty(summary.key);
    let step = summary.key.sample_step() as u16;
    let mut columns = vec![Vec::new(); N * N];
    let mut add = |x: usize, z: usize, lo, hi, material| {
        if lo >= hi || mask.covered(x, z) {
            return;
        }
        if block::info(material).is_opaque {
            columns[z * N + x].push((lo, hi));
        } else if block::accepts_opacity(material) && !block::is_glass(material) {
            // 叶片和冰仍由深度着色器按贴图 alpha 裁剪，玻璃走体积透射。
            let (x, z) = (x as u16 * step, z as u16 * step);
            mesh.material_box([x, lo, z], [x + step, hi, z + step], material);
        }
    };

    // 已生成区按存档面片自下而上展开，与显示网格使用相同的采样范围。
    let mut saved = NearMask::default();
    for &patch in &summary.patches {
        let (lo, hi, material, _) = patch.planes();
        for z in patch.z as usize..patch.end_z as usize {
            for x in patch.x as usize..patch.end_x as usize {
                saved.0[z] |= 1 << x;
                add(x, z, lo, hi, material);
            }
        }
    }
    let fallback = dominant_material(summary);
    for z in 0..N {
        for x in 0..N {
            if saved.covered(x, z) {
                continue;
            }
            let i = z * GRID + x;
            if summary.layers.is_empty() {
                add(x, z, 0, summary.height_grid[i], fallback);
            }
            for layer in &summary.layers {
                add(x, z, layer.bottom[i], layer.top[i], layer.material(i));
            }
        }
    }
    mesh::shadow::sun_quads(&columns, step, |corners| {
        // 不透明深度只使用位置，朝向由四角绕序决定。
        mesh.quad(corners, TOP_FACE, block::STONE);
    });
    mesh.append_forest(summary, mask);
    mesh.append_near_shadow_joins(joins);
    mesh
}
