//! 不用失效算法选择参照页。整页直接读取场景，用三角形原始顶点核对打包后的段与通道。
use crate::{
    measure::{Packet, Work, micros},
    scene::{Cell, HEIGHT, Scene},
};
use content::block::{self, Geometry};
use grid::coords::{ChunkPos, SectionPos};
use mesh::{
    Vertex, YRange, build_mesh_input,
    cluster::ClusterPos,
    update::{Band, affected, bands},
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

pub type Surface = BTreeMap<SectionPos, [Vec<Vertex>; 3]>;

pub fn reference(scene: &Scene, pages: impl IntoIterator<Item = ChunkPos>) -> Surface {
    let mut result = Surface::new();
    for pos in pages {
        let origin = ClusterPos::from_chunk(pos).origin();
        let mesh = build_mesh_input(scene, pos, true, origin, 1, YRange::full(HEIGHT)).unwrap();
        assert_eq!(mesh.holes, 0);
        let mut indices = mesh.indices.as_slice();
        for (layer, count) in mesh.section_counts.into_iter().enumerate() {
            let (part, tail) = indices.split_at(count as usize);
            indices = tail;
            if part.is_empty() {
                continue;
            }
            let key = SectionPos::new(pos.x, layer as i32, pos.z);
            let (triangles, tail) = part.as_chunks::<3>();
            assert!(tail.is_empty(), "{key:?} 索引数应当是三的倍数");
            for tri in triangles {
                let v = mesh.vertices[tri[0] as usize];
                let pass = if v.is_model_corner() {
                    0
                } else {
                    let model = block::info((v.packed >> Vertex::BLOCK_SHIFT) as u16).model;
                    match model.geometry {
                        Geometry::Fluid => 2,
                        Geometry::Invisible | Geometry::PlantInstance => continue,
                        _ => usize::from(model.uses_translucent_pass()),
                    }
                };
                result.entry(key).or_default()[pass]
                    .extend(tri.iter().map(|&i| mesh.vertices[i as usize]));
            }
        }
        assert!(indices.is_empty());
    }
    result
}

pub fn insert(surface: &mut Surface, packet: &Packet, visible: impl Fn(SectionPos) -> bool) {
    for part in &packet.packed.parts {
        if !visible(part.owner) {
            continue;
        }
        let passes = std::array::from_fn(|i| {
            let range = &part.passes[i];
            packet.packed.indices[range.start as usize..range.end as usize]
                .iter()
                .map(|&v| packet.vertices[v as usize])
                .collect::<Vec<_>>()
        });
        if passes.iter().any(|p| !p.is_empty()) {
            assert!(
                surface.insert(part.owner, passes).is_none(),
                "重复绘制 {:?}",
                part.owner
            );
        }
    }
}

pub fn compare(actual: &Surface, expected: &Surface, case: &str) -> Result<(), String> {
    for key in actual.keys().chain(expected.keys()) {
        if actual.get(key) == expected.get(key) {
            continue;
        }
        for pass in 0..3 {
            let a = actual.get(key).map_or(&[][..], |v| v[pass].as_slice());
            let b = expected.get(key).map_or(&[][..], |v| v[pass].as_slice());
            if a != b {
                let i = a
                    .iter()
                    .zip(b)
                    .position(|(a, b)| a != b)
                    .unwrap_or(a.len().min(b.len()));
                return Err(format!(
                    "{case} {key:?} 通道 {pass} 顶点 {i}，局部 {:?}，整页 {:?}",
                    a.get(i),
                    b.get(i)
                ));
            }
        }
    }
    Ok(())
}

fn neighborhood(cells: &[Cell]) -> BTreeSet<(i32, i32)> {
    let mut pages = BTreeSet::new();
    for &[x, _, z] in cells {
        let p = ChunkPos::from_block(x, z);
        for dx in -1..=1 {
            for dz in -1..=1 {
                pages.insert((p.x + dx, p.z + dz));
            }
        }
    }
    pages
}

fn full(scene: &Scene, cells: &[Cell]) -> Surface {
    reference(
        scene,
        neighborhood(cells)
            .into_iter()
            .map(|(x, z)| ChunkPos::new(x, z)),
    )
}

fn verify_patches(
    before: &Surface,
    after: &Surface,
    dirty: &BTreeSet<SectionPos>,
    packets: &[Packet],
    label: &str,
) -> Result<(), String> {
    let mut result = before.clone();
    result.retain(|key, _| !dirty.contains(key));
    for packet in packets {
        insert(&mut result, packet, |_| true);
    }
    compare(&result, after, label)
}

fn edges() -> Result<(), String> {
    for (cell, count) in [
        ([8, 24, 8], 1),
        ([-1, 24, 8], 2),
        ([-1, 24, 0], 4),
        ([-1, 31, 0], 8),
        ([8, 0, 8], 1),
        ([8, 2047, 8], 1),
    ] {
        if affected([cell], HEIGHT).len() != count {
            return Err(format!("{cell:?} 应涉及 {count} 段"));
        }
    }
    let mut scene = Scene::flat();
    scene.edit(&[[-1, 31, -1]], block::STONE);
    let cells = [[0, 32, 0]];
    let diagonal = SectionPos::new(-1, 1, -1);
    for id in [block::STONE, block::AIR] {
        let before = full(&scene, &cells);
        scene.edit(&cells, id);
        let after = full(&scene, &cells);
        if before.get(&diagonal) == after.get(&diagonal) {
            return Err(format!("修改 {cells:?} 后对角段 {diagonal:?} 的 AO 应变化"));
        }
        let dirty = affected(cells, HEIGHT);
        let packets: Vec<_> = bands(&dirty)
            .into_iter()
            .map(|b| Work::default().page(&scene, b.page(), Some(b)))
            .collect();
        verify_patches(&before, &after, &dirty, &packets, "对角 AO")?;
    }
    Ok(())
}

// 3db3c2b 固定离屏样本的实际写入字节。每个点分别记录放置、拆除的整簇/整页/按段值。
const SAMPLES: [(u32, Cell, [[usize; 3]; 2]); 8] = [
    (
        42,
        [24, 425, 24],
        [[383112, 39744, 36216], [383112, 39744, 36216]],
    ),
    (
        42,
        [56, 429, 24],
        [[752976, 23976, 19584], [752616, 23616, 19224]],
    ),
    (
        42,
        [56, 455, 56],
        [[1501488, 21024, 19152], [1500840, 20376, 18504]],
    ),
    (
        42,
        [63, 461, 63],
        [[1501272, 90720, 62712], [1500840, 90288, 62280]],
    ),
    (
        999,
        [24, 120, 24],
        [[246744, 14328, 14256], [246024, 13608, 13536]],
    ),
    (
        999,
        [56, 118, 24],
        [[620208, 37872, 33696], [619776, 37440, 33264]],
    ),
    (
        999,
        [56, 119, 56],
        [[947016, 17568, 17496], [947160, 17712, 17640]],
    ),
    (
        999,
        [63, 121, 63],
        [[947664, 61992, 61704], [947160, 61488, 61200]],
    ),
];

pub fn run() -> Result<String, String> {
    edges()?;
    let mut csv = String::from(
        "seed,case,x,y,z,block,unit,cells,dirty,changed,tasks,snapshot_bytes,snapshot_us,build_us,pack_us,vertices,indices,writes,bytes\n",
    );
    for seed in [42, 999] {
        let mut scene = Scene::natural(seed);
        let mut cases = Vec::new();
        for &(s, cell @ [x, y, z], expected) in &SAMPLES {
            if seed != s {
                continue;
            }
            if scene.surface_y(x, z) != y
                || scene.get(cell) != block::AIR
                || scene.get([x, y - 1, z]) == block::AIR
            {
                return Err(format!("种子 {seed} 的 {cell:?} 不是地表上第一格"));
            }
            cases.push(("surface", vec![cell], Some(expected)));
        }
        cases.push(("row", (20..28).map(|x| [x, 520, 24]).collect(), None));
        cases.push((
            "column",
            (0..8).map(|i| [24, 520 + 16 * i, 24]).collect(),
            None,
        ));
        for (case, cells, golden) in cases {
            let [x, y, z] = cells[0];
            let clusters: BTreeSet<_> = neighborhood(&cells)
                .into_iter()
                .map(|(x, z)| ClusterPos::from_chunk(ChunkPos::new(x, z)))
                .collect();
            let dirty = affected(cells.iter().copied(), HEIGHT);
            let pages: BTreeSet<_> = dirty.iter().map(|s| (s.x, s.z)).collect();
            let expected = match (case, x) {
                ("column", _) => 8,
                ("surface", 63) => 4,
                _ => 1,
            };
            if dirty.len() != expected || (case == "column" && bands(&dirty).len() != 1) {
                return Err(format!("{seed} {case} {cells:?} 段数或分组错误 {dirty:?}"));
            }
            let mut before = full(&scene, &cells);
            for (step, id) in [block::STONE, block::AIR].into_iter().enumerate() {
                scene.edit(&cells, id);
                let after = full(&scene, &cells);
                let changed = dirty
                    .iter()
                    .filter(|s| before.get(s) != after.get(s))
                    .count();
                let label = format!("{seed} {case} {cells:?} -> {id}");
                for (method, name) in ["cluster", "page", "section", "band"]
                    .into_iter()
                    .enumerate()
                {
                    if name == "band" && case != "column" {
                        continue;
                    }
                    let mut work = Work::default();
                    let packets: Vec<_> = match name {
                        "cluster" => clusters.iter().map(|&c| work.cluster(&scene, c)).collect(),
                        "page" => pages
                            .iter()
                            .map(|&(x, z)| work.page(&scene, ChunkPos::new(x, z), None))
                            .collect(),
                        _ => {
                            let groups = if name == "band" {
                                bands(&dirty)
                            } else {
                                dirty.iter().copied().map(Band::single).collect()
                            };
                            groups
                                .into_iter()
                                .map(|b| work.page(&scene, b.page(), Some(b)))
                                .collect()
                        }
                    };
                    if method >= 2 {
                        verify_patches(&before, &after, &dirty, &packets, &label)?;
                    }
                    let bytes = packets.iter().map(Packet::bytes).sum::<usize>();
                    if let Some(reference) = golden
                        && bytes != reference[step][method]
                    {
                        return Err(format!(
                            "{label} {name} 工位 {bytes} B，离屏样本 {} B",
                            reference[step][method]
                        ));
                    }
                    let vertices: usize = packets.iter().map(|p| p.vertices.len()).sum();
                    let indices: usize = packets.iter().map(|p| p.packed.indices.len()).sum();
                    let writes = packets.iter().filter(|p| p.bytes() > 0).count();
                    writeln!(
                        csv,
                        "{seed},{case},{x},{y},{z},{id},{name},{},{},{changed},{},{},{:.3},{:.3},{:.3},{vertices},{indices},{writes},{bytes}",
                        cells.len(),dirty.len(),work.tasks,work.snapshot_bytes,
                        micros(work.snapshot_time),micros(work.build_time),micros(work.pack_time)
                    ).unwrap();
                }
                before = after;
            }
        }
    }
    Ok(csv)
}

#[test]
fn diagonal_ao_matches_the_independent_full_neighborhood() {
    edges().unwrap();
}
