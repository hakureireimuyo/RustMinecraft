//! 宿主计时。任务按页或同页连续高度执行，打包时保留段号，空段由请求集合表达。
use crate::scene::Scene;
use grid::coords::{ChunkPos, SectionPos};
use mesh::{
    MeshData, Vertex, build_snapshot,
    cluster::{ClusterPos, RENDER_CLUSTER_CHUNKS},
    pack::{Packed, pack_cells},
    snapshot, snapshot_bytes,
    update::Band,
};
use std::time::{Duration, Instant};

pub const PAGE_COUNT: usize = RENDER_CLUSTER_CHUNKS * RENDER_CLUSTER_CHUNKS;

#[derive(Default)]
pub struct Work {
    pub tasks: usize,
    pub snapshot_bytes: usize,
    pub snapshot_time: Duration,
    pub build_time: Duration,
    pub pack_time: Duration,
}

pub fn micros(time: Duration) -> f64 {
    time.as_secs_f64() * 1e6
}

pub struct Packet {
    pub vertices: Vec<Vertex>,
    pub packed: Packed<SectionPos>,
}

impl Packet {
    pub fn bytes(&self) -> usize {
        if self.packed.indices.is_empty() {
            return 0;
        }
        self.vertices.len() * size_of::<Vertex>() + self.packed.indices.len() * size_of::<u32>()
    }
}

pub struct Built {
    pos: ChunkPos,
    data: MeshData,
}

impl Work {
    pub fn build(&mut self, scene: &Scene, pos: ChunkPos, band: Option<Band>) -> Built {
        let origin = ClusterPos::from_chunk(pos).origin();
        let start = Instant::now();
        let input = snapshot(scene, pos, origin, 1).expect("固定场景缺少邻页");
        self.snapshot_time += start.elapsed();
        self.snapshot_bytes += snapshot_bytes(&input);
        self.tasks += 1;
        let start = Instant::now();
        let data = match band {
            Some(band) => input
                .build_band(band, true)
                .expect("缺少精确页或高度不匹配"),
            None => build_snapshot(&input, true),
        };
        self.build_time += start.elapsed();
        assert_eq!(data.holes, 0, "{pos:?}");
        Built { pos, data }
    }

    pub fn pack(&mut self, pages: Vec<Built>) -> Packet {
        let start = Instant::now();
        let mut vertices = Vec::new();
        let mut parts = Vec::new();
        for Built { pos, data } in pages {
            let base = vertices.len() as u32;
            vertices.extend(data.vertices);
            let mut rest = data.indices.as_slice();
            for (layer, count) in data.section_counts.into_iter().enumerate() {
                if count == 0 {
                    continue;
                }
                let (section, tail) = rest.split_at(count as usize);
                let key = SectionPos::new(pos.x, layer as i32, pos.z);
                let indices = section.iter().map(|&i| base + i).collect::<Vec<_>>();
                parts.push((key, indices));
                rest = tail;
            }
            assert!(rest.is_empty());
        }
        // 与聚簇剔除格顺序一致，跨页的顶面或模型沿用发射者的段号。
        parts.sort_unstable_by_key(|(s, _)| (s.y, s.z, s.x));
        let (owners, cells): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
        let packed = pack_cells(&vertices, cells, |i, _| owners[i]);
        self.pack_time += start.elapsed();
        Packet { vertices, packed }
    }

    pub fn page(&mut self, scene: &Scene, pos: ChunkPos, band: Option<Band>) -> Packet {
        let built = self.build(scene, pos, band);
        self.pack(vec![built])
    }

    pub fn cluster(&mut self, scene: &Scene, cluster: ClusterPos) -> Packet {
        let pages = (0..PAGE_COUNT)
            .map(|i| self.build(scene, cluster.chunk_at(i), None))
            .collect();
        self.pack(pages)
    }
}
