//! 游戏离屏验收适配器。用实际聚簇打包器和 GPU 暂存环验证共享网格。
use super::*;
use crate::render::mesh::SharedMeshPool;
use crate::world::coords::SectionPos;
use crate::world::mesher::local_update::scene;
use crate::world::{MapKind, block};
use mesh::update::{Band, affected};

mod overlay;

struct Packed {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    opaque: u32,
    translucent: u32,
    sections: Vec<(SectionPos, SectionDraw)>,
}

struct Resident {
    mesh: SharedMesh,
    sections: Vec<(SectionPos, SectionDraw)>,
}

fn prepare(world: &World, cluster: ClusterPos, band: Option<Band>) -> Packed {
    let page = band.map(Band::page);
    let mut partial = PartialCluster::new(1, world.height(), 0);
    for idx in 0..partial.meshed.len() {
        let pos = cluster.chunk_at(idx);
        if page.is_some_and(|target| target != pos) {
            continue;
        }
        assert!(world.chunk(pos).is_some() && world.has_neighbors(pos));
        let input = mesher::snapshot(world, pos, cluster.origin(), 1).unwrap();
        let data = match band {
            Some(band) => input.build_band(band, true).unwrap(),
            None => mesher::build_snapshot(&input, true),
        };
        assert_eq!(data.holes, 0);
        partial.append_mesh(idx, data);
    }

    // pack_cells 会压掉空段。保留压缩前的格号，跨段模型的包围盒不能用于反推归属。
    let per_layer = partial.meshed.len();
    let keys: Vec<_> = partial
        .cell_indices
        .iter()
        .enumerate()
        .filter(|(_, indices)| !indices.is_empty())
        .map(|(i, _)| {
            let pos = cluster.chunk_at(i % per_layer);
            SectionPos::new(pos.x, (i / per_layer) as i32, pos.z)
        })
        .collect();
    let (indices, draws, opaque, translucent) = partial.pack_cells(cluster.origin());
    assert_eq!(keys.len(), draws.len());
    Packed {
        vertices: partial.vertices,
        indices,
        opaque,
        translucent,
        sections: keys.into_iter().zip(draws).collect(),
    }
}

// 先把整批写入新范围。失败时回收本批已经分配的范围，调用者继续使用旧表。
fn upload(
    gpu: &GpuContext,
    pool: &mut SharedMeshPool,
    belt: &mut wgpu::util::StagingBelt,
    frame: u64,
    packets: Vec<Packed>,
) -> Option<Vec<Resident>> {
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let mut ready = Vec::with_capacity(packets.len());
    let count = packets.len();
    for packet in packets {
        let Some(mesh) = pool.allocate_mesh_staged(
            &gpu.device,
            belt,
            &mut encoder,
            &packet.vertices,
            &packet.indices,
            packet.opaque,
            packet.translucent,
        ) else {
            break;
        };
        ready.push(Resident {
            mesh,
            sections: packet.sections,
        });
    }
    belt.finish_and_recall_on_submit(&encoder);
    gpu.queue.submit([encoder.finish()]);
    if ready.len() == count {
        return Some(ready);
    }
    for item in ready {
        pool.retire_mesh(item.mesh, frame);
    }
    None
}
