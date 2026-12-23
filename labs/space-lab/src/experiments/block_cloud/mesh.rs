use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::voxel::{
    ArchetypeChoice, BLOCK_FACES, BLOCK_XZ, BLOCK_Y, BX, BY, BZ, BoxCloud, CloudArchetype,
    CloudStats, ENV_DEPTH, ENV_HEIGHT, ENV_WIDTH, PROTOTYPE_COUNT, generate_cloud_with_archetype,
};

pub const BASE_HEIGHT: f32 = 22.0;
pub const SPACING: f32 = 112.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CloudVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// [local_thickness (0..1), height_norm (0..1), sky_openness (0..1), block_tag (1..N, or 0 ground)]
    pub intrinsic: [f32; 4],
    /// Soft macro optical shadow along [+X, -X, +Z, -Z] in prototype space.
    pub occ_cardinal: [f32; 4],
}

pub struct PrototypeMesh {
    pub archetype: CloudArchetype,
    pub stats: CloudStats,
    pub vertices: Vec<CloudVertex>,
    pub indices: Vec<u32>,
}

pub struct SceneMesh {
    pub vertices: Vec<CloudVertex>,
    pub indices: Vec<u32>,
    pub clouds: Vec<CloudStats>,
}

fn world_point_is_solid(cloud: &BoxCloud, x: f32, y: f32, z: f32) -> bool {
    if !(0.0..ENV_HEIGHT).contains(&y) {
        return false;
    }
    let fx = (x + ENV_WIDTH * 0.5) / BLOCK_XZ;
    let fy = y / BLOCK_Y;
    let fz = (z + ENV_DEPTH * 0.5) / BLOCK_XZ;
    if fx < 0.0 || fy < 0.0 || fz < 0.0 {
        return false;
    }
    cloud.is_solid(
        fy.floor() as isize,
        fx.floor() as isize,
        fz.floor() as isize,
    )
}

fn evaluate_optical_attributes(cloud: &BoxCloud, pos: Vec3) -> (f32, f32, [f32; 4]) {
    let mut mass_hits = 0.0f32;
    let mut mass_total = 0.0f32;
    for dy in [-3.5f32, 0.0, 3.5] {
        for dz in [-5.0f32, 0.0, 5.0] {
            for dx in [-5.0f32, 0.0, 5.0] {
                let w = if dx == 0.0 && dy == 0.0 && dz == 0.0 {
                    2.0
                } else {
                    1.0
                };
                mass_total += w;
                if world_point_is_solid(cloud, pos.x + dx, pos.y + dy, pos.z + dz) {
                    mass_hits += w;
                }
            }
        }
    }
    let local_thickness = (mass_hits / mass_total * 1.55).clamp(0.15, 1.0);

    let mut overhead_block = 0.0f32;
    for &(up_y, spread, weight) in &[
        (4.0f32, 2.0f32, 0.24f32),
        (8.5, 4.0, 0.24),
        (14.0, 6.0, 0.20),
    ] {
        let mut hits = 0.0f32;
        for [ox, oz] in [
            [0.0f32, 0.0],
            [spread, 0.0],
            [-spread, 0.0],
            [0.0, spread],
            [0.0, -spread],
        ] {
            if world_point_is_solid(cloud, pos.x + ox, pos.y + up_y, pos.z + oz) {
                hits += 0.2;
            }
        }
        overhead_block += hits * weight;
    }
    let sky_openness = (1.0 - overhead_block).clamp(0.28, 1.0);

    const DIRS: [[f32; 2]; 4] = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
    const STEPS: [(f32, f32); 5] = [
        (5.5, 0.28),
        (11.5, 0.24),
        (18.5, 0.20),
        (26.5, 0.16),
        (36.0, 0.12),
    ];
    let mut cardinal = [0.0f32; 4];
    for (dir_idx, &[dx, dz]) in DIRS.iter().enumerate() {
        let perp = [-dz, dx];
        let mut occ = 0.0f32;
        for &(dist, weight) in &STEPS {
            let spread = dist * 0.18;
            let mut sub = 0.0f32;
            for s in [-1.0f32, 0.0, 1.0] {
                let sx = pos.x + dx * dist + perp[0] * spread * s;
                let sy = pos.y + 0.56 * dist;
                let sz = pos.z + dz * dist + perp[1] * spread * s;
                if world_point_is_solid(cloud, sx, sy, sz) {
                    sub += 1.0 / 3.0;
                }
            }
            occ += sub * weight;
        }
        cardinal[dir_idx] = occ.clamp(0.0, 1.0);
    }

    (local_thickness, sky_openness, cardinal)
}

/// Emits the watertight outer shell of coarse blocks, subdividing each exposed block
/// face `2 x 2` so smooth macro shading interpolates cleanly across crisp orthogonal faces.
pub fn append_cloud_mesh(
    cloud: &BoxCloud,
    offset: Vec3,
    vertices: &mut Vec<CloudVertex>,
    indices: &mut Vec<u32>,
) {
    let base_x = -ENV_WIDTH * 0.5;
    let base_z = -ENV_DEPTH * 0.5;
    let top_inv = 1.0 / cloud.stats.top_height.max(1.0);
    let scale = Vec3::new(BLOCK_XZ, BLOCK_Y, BLOCK_XZ);

    for iy in 0..BY {
        let y0 = (iy as f32) * BLOCK_Y;
        let block_tag = (iy + 1) as f32;
        for iz in 0..BZ {
            let z0 = base_z + (iz as f32) * BLOCK_XZ;
            for ix in 0..BX {
                if !cloud.is_solid(iy as isize, ix as isize, iz as isize) {
                    continue;
                }
                let x0 = base_x + (ix as f32) * BLOCK_XZ;
                let cell_min = Vec3::new(x0, y0, z0);

                for face in BLOCK_FACES {
                    if cloud.is_solid(
                        iy as isize + face.neighbor_step[0],
                        ix as isize + face.neighbor_step[1],
                        iz as isize + face.neighbor_step[2],
                    ) {
                        continue;
                    }
                    let normal_f = [
                        face.normal[0] as f32,
                        face.normal[1] as f32,
                        face.normal[2] as f32,
                    ];
                    let n_vec = Vec3::from_array(normal_f);
                    let f_origin = Vec3::from_array(face.origin);
                    let f_u = Vec3::from_array(face.axis_u);
                    let f_v = Vec3::from_array(face.axis_v);

                    for sv in 0..2 {
                        let v0 = sv as f32 * 0.5;
                        let v1 = v0 + 0.5;
                        for su in 0..2 {
                            let u0 = su as f32 * 0.5;
                            let u1 = u0 + 0.5;
                            let start = vertices.len() as u32;
                            for [cu, cv] in [[u0, v0], [u1, v0], [u1, v1], [u0, v1]] {
                                let unit_p = f_origin + f_u * cu + f_v * cv;
                                let local_pos = cell_min + unit_p * scale;
                                let (thickness, sky_open, occ_cardinal) =
                                    evaluate_optical_attributes(cloud, local_pos + n_vec * 0.4);
                                let world_pos = local_pos + offset;
                                vertices.push(CloudVertex {
                                    position: [world_pos.x, world_pos.y, world_pos.z],
                                    normal: normal_f,
                                    intrinsic: [
                                        thickness,
                                        (local_pos.y * top_inv).clamp(0.0, 1.0),
                                        sky_open,
                                        block_tag,
                                    ],
                                    occ_cardinal,
                                });
                            }
                            indices.extend_from_slice(&[
                                start,
                                start + 1,
                                start + 2,
                                start,
                                start + 2,
                                start + 3,
                            ]);
                        }
                    }
                }
            }
        }
    }
}

pub fn build_prototype_library(
    seed: u32,
    erosion: f32,
    choice: ArchetypeChoice,
) -> Vec<PrototypeMesh> {
    (0..PROTOTYPE_COUNT)
        .map(|slot| {
            let archetype = choice.resolve(slot);
            let proto_seed =
                seed.wrapping_add((slot as u32).wrapping_mul(0x9E37_79B9)) ^ (slot as u32 * 7919);
            let cloud = generate_cloud_with_archetype(proto_seed, erosion, archetype);
            let mut vertices = Vec::new();
            let mut indices = Vec::new();
            append_cloud_mesh(&cloud, Vec3::ZERO, &mut vertices, &mut indices);
            PrototypeMesh {
                archetype,
                stats: cloud.stats,
                vertices,
                indices,
            }
        })
        .collect()
}

pub fn build_near_scene(seed: u32, count: u32, erosion: f32, choice: ArchetypeChoice) -> SceneMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut clouds = Vec::new();
    let count = count.max(1);
    for cloud_index in 0..count {
        let archetype = match choice {
            ArchetypeChoice::Auto if count == 1 => CloudArchetype::from_slot((seed as usize) % 3),
            other => other.resolve(cloud_index as usize),
        };
        let cloud =
            generate_cloud_with_archetype(seed.wrapping_add(cloud_index), erosion, archetype);
        clouds.push(cloud.stats);
        let offset_x = (cloud_index as f32 - (count - 1) as f32 * 0.5) * SPACING;
        append_cloud_mesh(
            &cloud,
            Vec3::new(offset_x, BASE_HEIGHT, 0.0),
            &mut vertices,
            &mut indices,
        );
    }
    append_ground(&mut vertices, &mut indices);
    SceneMesh {
        vertices,
        indices,
        clouds,
    }
}

#[allow(clippy::manual_is_multiple_of)]
fn append_ground(vertices: &mut Vec<CloudVertex>, indices: &mut Vec<u32>) {
    let tile = 8.0f32;
    let half = 420.0f32;
    let count = (half * 2.0 / tile) as i32;
    for iz in 0..count {
        for ix in 0..count {
            let x0 = -half + ix as f32 * tile;
            let z0 = -half + iz as f32 * tile;
            let x1 = x0 + tile;
            let z1 = z0 + tile;
            let center = ((x0 + x1) * 0.5).hypot((z0 + z1) * 0.5);
            let mix = ((center - 80.0) / 340.0).clamp(0.0, 1.0);
            let near = if (ix + iz) % 2 == 0 {
                Vec3::new(0.105, 0.145, 0.195)
            } else {
                Vec3::new(0.090, 0.128, 0.176)
            };
            let far = Vec3::new(0.24, 0.34, 0.45);
            let color = near.lerp(far, mix);
            let start = vertices.len() as u32;
            for (x, z) in [(x0, z0), (x0, z1), (x1, z1), (x1, z0)] {
                vertices.push(CloudVertex {
                    position: [x, 0.0, z],
                    normal: [0.0, 1.0, 0.0],
                    intrinsic: [1.0, 0.0, 1.0, 0.0],
                    occ_cardinal: [color.x, color.y, color.z, 1.0],
                });
            }
            indices.extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
        }
    }
}
