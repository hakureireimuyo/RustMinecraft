//! 仅供离屏实验。复用生产快照、贪心建网、分通道打包和共享显存池。

use super::*;
use crate::render::mesh::SharedMeshPool;
use crate::world::coords::SectionPos;
use crate::world::mesher::local_update::{affected, batch_cases, build_band, scene};
use crate::world::{MapKind, block};
use mc_simulation::Cell;

mod overlay;

#[derive(Clone, Copy)]
enum Unit {
    Cluster(ClusterPos),
    Page(ChunkPos),
    Band(SectionPos, SectionPos),
}

#[derive(Default)]
struct Work {
    snapshots: usize,
    snapshot_bytes: usize,
    snapshot_time: Duration,
    build_time: Duration,
}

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

fn prepare(world: &World, unit: Unit, work: &mut Work) -> Packed {
    let (cluster, page) = match unit {
        Unit::Cluster(cp) => (cp, None),
        Unit::Page(pos) => (ClusterPos::from_chunk(pos), Some(pos)),
        Unit::Band(section, _) => {
            let pos = ChunkPos::new(section.x, section.z);
            (ClusterPos::from_chunk(pos), Some(pos))
        }
    };
    let mut partial = PartialCluster::new(1, world.height(), 0);
    for idx in 0..partial.meshed.len() {
        let pos = cluster.chunk_at(idx);
        if page.is_some_and(|target| target != pos) {
            continue;
        }
        assert!(world.chunk(pos).is_some() && world.has_neighbors(pos));
        let start = Instant::now();
        let input = mesher::snapshot(world, pos, cluster.origin(), 1).unwrap();
        work.snapshot_time += start.elapsed();
        work.snapshot_bytes += mesher::snapshot_bytes(&input);
        work.snapshots += 1;
        let start = Instant::now();
        let data = match unit {
            Unit::Band(first, last) => build_band(&input, first, last),
            _ => mesher::build_snapshot(&input, true),
        };
        work.build_time += start.elapsed();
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

fn current_clusters(page: ChunkPos) -> Vec<Unit> {
    let mut clusters = BTreeSet::new();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let pos = ChunkPos::new(page.x + dx, page.z + dz);
            clusters.insert(ClusterPos::from_chunk(pos).coords());
        }
    }
    clusters
        .into_iter()
        .map(|(x, z)| Unit::Cluster(ClusterPos { x, z }))
        .collect()
}

fn workloads(world: &World) -> Vec<(&'static str, Vec<Cell>)> {
    let mut cases = Vec::new();
    for (x, z) in [(24, 24), (56, 24), (56, 56), (63, 63)] {
        let y = (0..world.height() as i32)
            .rev()
            .find(|&y| world.block_at(x, y, z) != block::AIR)
            .unwrap()
            + 1;
        cases.push(("surface", vec![[x, y, z]]));
    }
    cases.extend(batch_cases());
    cases
}

fn strategies(world: &World, cells: &[Cell]) -> Vec<(&'static str, Vec<Unit>)> {
    let [x, _, z] = cells[0];
    let page = ChunkPos::from_block(x, z);
    for &[cx, cy, cz] in cells {
        assert_eq!(ChunkPos::from_block(cx, cz), page);
        assert_eq!(world.block_at(cx, cy, cz), block::AIR);
    }
    let dirty = affected(cells.iter().copied(), world.height());
    let pages: BTreeSet<_> = dirty.iter().map(|s| (s.x, s.z)).collect();
    let mut strategies = vec![
        ("cluster", current_clusters(page)),
        (
            "page",
            pages
                .iter()
                .map(|&(x, z)| Unit::Page(ChunkPos::new(x, z)))
                .collect(),
        ),
        ("section", dirty.iter().map(|&s| Unit::Band(s, s)).collect()),
    ];
    if pages.len() == 1 && dirty.len() > 1 {
        let first = *dirty.first().unwrap();
        let last = *dirty.last().unwrap();
        assert_eq!((last.y - first.y + 1) as usize, dirty.len());
        strategies.push(("band", vec![Unit::Band(first, last)]));
    }
    strategies
}

#[test]
#[ignore = "需要可用的 wgpu 离屏设备，单独以 release 运行"]
fn compare_upload_granularity() {
    let gpu = GpuContext::headless(320, 180);
    let mut pool = SharedMeshPool::new();
    let mut belt = wgpu::util::StagingBelt::new(gpu.device.clone(), 4 * 1024 * 1024);
    let mut frame = 0;
    println!(
        "LOCAL,seed,round,case,x,y,z,block,unit,tasks,snapshot_bytes,snapshot_us,build_us,prepare_us,submit_us,writes,bytes,aligned_bytes"
    );
    for seed in [42, 999] {
        let mut world = scene(seed, MapKind::Natural, ChunkPos::new(3, 3), 144);
        for (case, cells) in workloads(&world) {
            let [x, y, z] = cells[0];
            let mut methods = strategies(&world, &cells);
            for round in 0..=3 {
                for id in [block::STONE, block::AIR] {
                    for &cell in &cells {
                        assert!(world.set_block(cell, id).unwrap());
                    }
                    for (label, units) in &methods {
                        let mut work = Work::default();
                        let start = Instant::now();
                        let packets = units
                            .iter()
                            .map(|&u| prepare(&world, u, &mut work))
                            .collect();
                        let prepare_us = start.elapsed().as_secs_f64() * 1e6;
                        let before = pool.stats();
                        let start = Instant::now();
                        let items = upload(&gpu, &mut pool, &mut belt, frame, packets).unwrap();
                        let submit_us = start.elapsed().as_secs_f64() * 1e6;
                        let after = pool.stats();
                        let aligned: u64 = items.iter().map(|i| i.mesh.byte_size).sum();
                        let bytes = after.writes_bytes - before.writes_bytes;
                        let writes = after.writes - before.writes;
                        println!(
                            "LOCAL,{seed},{round},{case},{x},{y},{z},{id},{label},{},{},{:.3},{:.3},{prepare_us:.3},{submit_us:.3},{writes},{bytes},{aligned}",
                            work.snapshots,
                            work.snapshot_bytes,
                            work.snapshot_time.as_secs_f64() * 1e6,
                            work.build_time.as_secs_f64() * 1e6
                        );
                        gpu.device
                            .poll(wgpu::PollType::wait_indefinitely())
                            .unwrap();
                        for item in items {
                            pool.retire_mesh(item.mesh, frame);
                        }
                        frame += 1;
                        pool.reclaim(frame);
                    }
                }
                methods.rotate_left(1);
            }
        }
    }
    pool.reclaim(frame + 2);
    assert_eq!(
        pool.stats().vertices.used_bytes + pool.stats().indices.used_bytes,
        0
    );
}
