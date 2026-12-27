//! Upload authored geometry once. A placed mesh only repeats corner indices and cell origins.
use crate::world::block;
use bytemuck::{Pod, Zeroable};
use glam::{DVec2, DVec3};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Corner {
    position_u: [f32; 4],
    normal_v: [f32; 4],
    tangent: [f32; 4],
    slot: [u32; 4],
}

fn corners(tri: &block::MeshTriangle, base: u32) -> [Corner; 3] {
    let [a, b, c] = tri.corners;
    let pos = |[x, y, z, ..]: [f32; 5]| DVec3::new(x.into(), y.into(), z.into());
    let uv = |[.., u, v]: [f32; 5]| DVec2::new(u.into(), v.into());
    let (pa, uv_a) = (pos(a), uv(a));
    let (ab, ac) = (pos(b) - pa, pos(c) - pa);
    let (duv_b, duv_c) = (uv(b) - uv_a, uv(c) - uv_a);
    let normal = ab.cross(ac).normalize().as_vec3();
    let sign = duv_b.perp_dot(duv_c).signum();
    let tangent = ((ab * duv_c.y - ac * duv_b.y) * sign)
        .normalize()
        .as_vec3();
    tri.corners.map(|[x, y, z, u, v]| Corner {
        position_u: [x, y, z, u],
        normal_v: normal.extend(v).to_array(),
        tangent: tangent.extend(sign as f32).to_array(),
        slot: [base + tri.material, u32::from(tri.node), 0, 0],
    })
}

pub(super) fn buffer(device: &wgpu::Device, faces: usize) -> wgpu::Buffer {
    let meshes = block::mesh_library();
    let base = (faces - meshes.materials.len()) as u32;
    let mut data: Vec<_> = meshes
        .triangles
        .iter()
        .flat_map(|tri| corners(tri, base))
        .collect();
    if data.is_empty() {
        data.push(Corner::zeroed());
    }
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("shared-model-corners"),
        contents: bytemuck::cast_slice(&data),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

#[test]
fn mirrored_uv_changes_tangent_handedness_but_not_surface_normal() {
    for sign in [1., -1.] {
        let tri = block::MeshTriangle {
            node: 0,
            material: 3,
            corners: [[0.; 5], [1., 0., 0., 1., 0.], [0., 1., 0., 0., sign]],
        };
        let [_, _, c] = corners(&tri, 222);
        assert_eq!(c.normal_v, [0., 0., 1., sign]);
        assert_eq!(c.tangent, [1., 0., 0., sign]);
        assert_eq!(c.slot[0], 225);
    }
}
