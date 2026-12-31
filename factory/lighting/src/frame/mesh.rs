//! Fixed material inputs isolate the lighting passes from texture streaming and LOD.

use glam::{IVec3, Vec3};
use mc_content::block::{self, Geometry};

use super::fixtures::Fixture;
use super::lightmap::Lightmap;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    albedo_alpha: [f32; 4],
    // Native uses emission/roughness. The lightmap pipeline uses block/sky/AO.
    material: [f32; 4],
}

pub(super) struct Mesh {
    pub vertices: Vec<Vertex>,
    pub opaque: u32,
}

fn linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl Mesh {
    pub fn build(f: &Fixture, lightmap: Option<&Lightmap<'_>>) -> Self {
        let mut vertices = Vec::new();
        let mut panes = Vec::new();
        let forward = (f.target - f.eye).normalize();
        let anchor = f.eye.floor();
        for (&pos, &id) in &f.blocks {
            let p = IVec3::from_array(pos);
            let base = (p - anchor.as_ivec3()).as_vec3();
            let info = block::info(id);
            let glass = block::is_glass(id);
            // Reference terrain multiplies sRGB by interpolated AO before linearization.
            let color = if lightmap.is_some() {
                Vec3::from_array(info.color.map(|v| v as f32 / 255.))
            } else {
                Vec3::from_array(info.color.map(linear))
            };
            let emission = info
                .model
                .active_lights()
                .iter()
                .map(|light| light.linear_rgb * light.intensity)
                .sum::<Vec3>();
            let vertex = |point: Vec3, normal: Vec3| Vertex {
                position: point.to_array(),
                normal: normal.to_array(),
                albedo_alpha: color.extend(if glass { 0.32 } else { 1. }).to_array(),
                material: match lightmap {
                    Some(map) => map.vertex(p, point - base, normal, emission != Vec3::ZERO),
                    None => emission.extend(if glass { 0.12 } else { 0.78 }).to_array(),
                },
            };
            match &info.model.geometry {
                Geometry::Cube => {
                    for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
                        for delta in [axis, -axis] {
                            if let Some(&other) = f.blocks.get(&(p + delta).to_array())
                                && (block::info(other).is_opaque || glass && other == id)
                            {
                                continue;
                            }
                            let n = delta.as_vec3();
                            let u = if axis == IVec3::X { Vec3::Y } else { Vec3::X };
                            let v = n.cross(u);
                            let center = base + 0.5 + 0.5 * n;
                            let a = center - 0.5 * (u + v);
                            let quad =
                                [a, a + u, a + u + v, a, a + u + v, a + v].map(|q| vertex(q, n));
                            if glass {
                                panes.push((center.dot(forward), quad));
                            } else {
                                vertices.extend(quad);
                            }
                        }
                    }
                }
                Geometry::Mesh(nodes) => {
                    let library = block::mesh_library();
                    for node in nodes.iter() {
                        for index in node.triangles.clone() {
                            let tri = &library.triangles[index as usize];
                            let [a, b, c] = tri
                                .corners
                                .map(|q| base + info.model.placement.point(Vec3::from_slice(&q)));
                            let Some(n) = (b - a).cross(c - a).try_normalize() else {
                                continue;
                            };
                            vertices.extend([a, b, c].map(|q| vertex(q, n)));
                        }
                    }
                }
                Geometry::Invisible | Geometry::Fluid | Geometry::PlantInstance => {}
            }
        }
        let opaque = vertices.len() as u32;
        panes.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, quad) in panes {
            vertices.extend(quad);
        }
        Self { vertices, opaque }
    }
}
