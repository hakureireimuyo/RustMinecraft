//! Separate tile-boundary effects from a change in terrain resolution.
use super::{Camera, Casters, Probe, RIDGE, Tile, build_cost};
use crate::frame::mountain::ridge::FLOOR;
use content::block;
use glam::IVec3;
use lighting_core::shadow;
use lod_core::TILE_SAMPLE_CELLS;
use terrain::{
    terrain::{Terrain, TerrainConfig},
    units::MAX_WORLD_HEIGHT,
};

pub(super) fn compare(
    probe: &Probe<'_>,
    camera: &Camera,
    time: f32,
    measure_costs: bool,
) -> Result<(), String> {
    const SEED: u32 = 42;
    const SIDE: usize = 2 * TILE_SAMPLE_CELLS;
    let terrain = Terrain::new(TerrainConfig::from_seed(SEED).with_height(MAX_WORLD_HEIGHT));
    let children = RIDGE.children().unwrap();
    let step = children[0].sample_step();
    let [ox, oz] = RIDGE.origin();
    let mut spans = Vec::new();
    let mut columns = Vec::with_capacity(SIDE * SIDE);
    for z in 0..SIDE {
        for x in 0..SIDE {
            let wx = ox + x as i32 * step;
            let wz = oz + z as i32 * step;
            terrain.sample_far_column(wx as f32, wz as f32, step, &mut spans);
            let opaque: Vec<_> = spans
                .iter()
                .filter(|span| block::info(span.material(span.end - 1)).is_opaque)
                .map(|span| (span.start, span.end))
                .collect();
            columns.push(opaque);
        }
    }
    // Align the terrain's center skyline with the receiver to test grazing rays
    // even when the unshifted patch entirely covers the ground grid.
    let sun = shadow::sun_direction(time);
    let mut horizon = f32::NEG_INFINITY;
    for x in 0..SIDE {
        let dx = (ox + x as i32 * step) as f32 - camera.position.x;
        let z = (camera.position.z + dx * sun.z / sun.x - oz as f32) / step as f32;
        if (0.0..SIDE as f32).contains(&z)
            && let Some(&(_, top)) = columns[z as usize * SIDE + x].last()
        {
            horizon = horizon.max(f32::from(top) - dx * sun.y / sun.x);
        }
    }
    if !horizon.is_finite() {
        return Err("自然地形中线没有可用于投影的实体段".into());
    }
    let offset = i32::from(FLOOR) - horizon.round() as i32;
    let multiple = columns.iter().filter(|c| c.len() > 1).count();
    println!(
        "natural | seed={SEED} origin=({ox},{oz}) step={step} columns={} multi={multiple} | whole vs four tiles at identical resolution",
        columns.len()
    );
    // Both runs borrow the very same columns. Only the tile perimeter changes.
    let (rows, _) = columns.as_chunks::<SIDE>();
    let patches = children.map(|key| {
        let [x, z] = key.origin();
        let left = ((x - ox) / step) as usize;
        let top = ((z - oz) / step) as usize;
        let patch: Vec<_> = rows[top..top + TILE_SAMPLE_CELLS]
            .iter()
            .flat_map(|row| &row[left..left + TILE_SAMPLE_CELLS])
            .collect();
        if measure_costs {
            build_cost("natural", key, &patch);
        }
        (key, patch)
    });
    for dy in [0, offset] {
        let whole = Tile::proxy_grid(IVec3::new(ox, dy, oz), step as u16, &columns);
        let split = patches.each_ref().map(|(key, patch)| {
            let [x, z] = key.origin();
            Tile::proxy_grid(IVec3::new(x, dy, z), step as u16, patch)
        });
        let reference = probe.measure(&[whole], camera, time, Casters::Sun)?;
        let candidate = probe.measure(&split, camera, time, Casters::Sun)?;
        reference.report(&format!("whole dy={dy}"), &reference);
        candidate.report(&format!("split dy={dy}"), &reference);
        candidate.check_shadow(&format!("自然地形分块 dy={dy}"), &reference)?;
        if dy == offset
            && (reference.shadowed() == 0 || reference.shadowed() == reference.visibility.len())
        {
            return Err("自然地形切线对照未同时覆盖受光区和阴影区".into());
        }
    }
    Ok(())
}
