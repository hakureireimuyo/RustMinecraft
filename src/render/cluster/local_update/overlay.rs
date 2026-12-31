//! 固定一个步长 1 聚簇。以原聚簇为底，已编辑段独立占用共享页，空段也覆盖旧范围。

use super::*;
use crate::camera::Camera;
use crate::render::RendererOptions;
use crate::settings::{Air, Settings};
use crate::texture::MaterialLibrary;
use mc_simulation::Cell;
use std::collections::BTreeMap;

const CLUSTER: ClusterPos = ClusterPos { x: 0, z: 0 };

#[derive(Default)]
struct Overlay {
    epoch: u64,
    dirty: BTreeSet<SectionPos>,
    live: BTreeMap<SectionPos, Resident>,
}

impl Overlay {
    fn invalidate(&mut self, world: &World, cells: &[Cell]) {
        self.epoch += 1;
        self.dirty
            .extend(affected(cells.iter().copied(), world.height()));
    }

    fn build(&self, world: &World) -> (u64, Vec<Packed>) {
        let mut work = Work::default();
        let packets = self
            .dirty
            .iter()
            .map(|&pos| prepare(world, Unit::Band(pos, pos), &mut work))
            .collect();
        (self.epoch, packets)
    }

    fn publish(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut Renderer,
        (epoch, packets): (u64, Vec<Packed>),
    ) -> bool {
        if epoch != self.epoch || self.dirty.is_empty() || packets.len() != self.dirty.len() {
            return false;
        }
        for (pos, packet) in self.dirty.iter().zip(&packets) {
            assert!(packet.sections.iter().all(|(owner, _)| owner == pos));
        }
        let frame = renderer.cluster_frame;
        let Some(items) = upload(
            gpu,
            &mut renderer.cluster_pool,
            &mut renderer.mesh_upload_belt,
            frame,
            packets,
        ) else {
            return false;
        };
        for (pos, item) in std::mem::take(&mut self.dirty).into_iter().zip(items) {
            if let Some(old) = self.live.insert(pos, item) {
                renderer.cluster_pool.retire_mesh(old.mesh, frame);
            }
        }
        renderer.mark_geometry_changed();
        renderer.invalidate_shadows();
        true
    }
}

// 测试适配器。每个连续区间临时作为一个只读绘制视图，让游戏的主通道和阴影
// 都能跳过被覆盖的旧索引。保留各段原有包围盒与透明排序。仅 Resident 拥有分配。
fn draw_views(
    source: &Resident,
    hidden: impl Fn(&SectionPos) -> bool,
    origin_slot: u32,
) -> Vec<ClusterMesh> {
    let mut views = Vec::new();
    for pass in 0..3 {
        let mut end = None;
        for (pos, draw) in &source.sections {
            let (start, count) = match pass {
                0 => (draw.index_start, draw.index_count),
                1 => (draw.translucent_start, draw.translucent_count),
                _ => (draw.water_start, draw.water_count),
            };
            if count == 0 || hidden(pos) {
                continue;
            }
            if end != Some(start) {
                let mut mesh = source.mesh;
                mesh.index.offset += u64::from(start) * 4;
                mesh.index.len = 0;
                mesh.opaque_count = 0;
                mesh.translucent_count = 0;
                mesh.index_count = 0;
                views.push(ClusterMesh {
                    mesh,
                    origin_slot,
                    origin: CLUSTER.origin(),
                    min_local: draw.min_local,
                    max_local: draw.max_local,
                    vertex_count: 0,
                    quads: 0,
                    faces: 0,
                    holes: 0,
                    step: 1,
                    sections: Vec::new(),
                });
            }
            let view = views.last_mut().unwrap();
            let offset = view.mesh.index_count;
            let opaque = if pass == 0 { count } else { 0 };
            let translucent = if pass == 1 { count } else { 0 };
            view.mesh.index_count += count;
            view.mesh.index.len += u64::from(count) * 4;
            view.mesh.opaque_count += opaque;
            view.mesh.translucent_count += translucent;
            view.min_local = view.min_local.min(draw.min_local);
            view.max_local = view.max_local.max(draw.max_local);
            view.sections.push(SectionDraw {
                index_start: offset,
                index_count: opaque,
                translucent_start: offset,
                translucent_count: translucent,
                water_start: offset,
                water_count: if pass == 2 { count } else { 0 },
                min_local: draw.min_local,
                max_local: draw.max_local,
                id: draw.id,
            });
            end = Some(start + count);
        }
    }
    views
}

fn compare_frame(
    gpu: &mut GpuContext,
    renderer: &mut Renderer,
    world: &World,
    base: &Resident,
    overlay: &Overlay,
    label: &str,
) -> Vec<u8> {
    let camera = Camera::new(Vec3::new(32., 10., 34.), 0., -0.45);
    renderer.update_environment(world, camera.position);
    assert!(renderer.clusters.is_empty());
    let slot = renderer.origin_slots.alloc(CLUSTER.origin());
    let mut views = draw_views(base, |key| overlay.live.contains_key(key), slot);
    for item in overlay.live.values() {
        views.extend(draw_views(item, |_| false, slot));
    }
    // 渲染只遍历值。临时键区分同一原点的多个只读视图，绝不交给流送或分配回收。
    for (i, view) in views.into_iter().enumerate() {
        renderer
            .clusters
            .insert(ClusterPos { x: i as i32, z: 0 }, Some(view));
    }
    renderer.render(gpu, &camera, crate::ui::UiFrame::default());
    let (w, h, local) = renderer.read_capture(gpu).unwrap();
    assert!(renderer.shadow_cache.iter().all(Option::is_some));
    let draws = renderer.stats.draws;
    let triangles = renderer.stats.triangles;
    renderer.clusters.clear();
    renderer.origin_slots.free(slot);

    // 对照直接用游戏整簇上传入口。全量结果单独持有自己的分配和原点槽。
    let mut partial = PartialCluster::new(1, world.height(), 0);
    for idx in 0..partial.meshed.len() {
        let data =
            mesher::build_mesh(world, CLUSTER.chunk_at(idx), true, CLUSTER.origin(), 1).unwrap();
        partial.append_mesh(idx, data);
    }
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.upload_cluster_staged(gpu, &mut encoder, CLUSTER, partial);
    renderer
        .mesh_upload_belt
        .finish_and_recall_on_submit(&encoder);
    gpu.queue.submit([encoder.finish()]);
    renderer.render(gpu, &camera, crate::ui::UiFrame::default());
    let (_, _, full) = renderer.read_capture(gpu).unwrap();
    let diff = full
        .chunks_exact(4)
        .zip(local.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    println!(
        "FRAME,{label},full_draws={},patch_draws={draws},triangles={triangles},changed_pixels={diff}",
        renderer.stats.draws
    );
    assert_eq!(renderer.stats.triangles, triangles);
    let dir = std::path::Path::new("captures/local-mesh");
    std::fs::create_dir_all(dir).unwrap();
    for (name, pixels) in [("full", &full), ("local", &local)] {
        image::save_buffer(
            dir.join(format!("{label}-{name}.png")),
            pixels,
            w,
            h,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    assert_eq!(diff, 0, "{label}");
    renderer.retire_all_cluster_meshes();
    local
}

#[test]
#[ignore = "需要可用的 wgpu 离屏设备，输出固定机位对照图"]
fn replacing_and_clearing_sections_matches_full_render() {
    let (w, h) = (640, 360);
    let mut gpu = GpuContext::headless(w, h);
    println!(
        "GPU {:?} {:?} {}",
        gpu.adapter_info.name, gpu.adapter_info.backend, gpu.adapter_info.driver_info
    );
    let settings = Settings {
        enhanced_lighting: true,
        shadows: true,
        atmosphere: Air::Clear,
        hiz: false,
        ..Default::default()
    };
    let options = RendererOptions {
        greedy: true,
        post: true,
        terrain_seed: 42,
        show_clouds: false,
    };
    let mut renderer = Renderer::new(&gpu, MaterialLibrary::builtins(), &settings, options);
    renderer.enable_capture(&gpu, w, h);
    renderer.set_time(14400.);
    renderer.freeze_time(true);
    let mut world = scene(42, MapKind::Superflat, ChunkPos::new(2, 2), 96);
    let left = [31, 6, 26];
    let right = [32, 6, 26];
    let high = [32, 16, 26];
    let glass = [30, 6, 26];
    let water = [34, 6, 26];
    for (cell, id) in [
        (right, block::STONE),
        (glass, block::GLASS),
        (water, block::WATER),
        (high, block::STONE),
    ] {
        assert!(world.set_block(cell, id).unwrap());
    }
    let initial = prepare(&world, Unit::Cluster(CLUSTER), &mut Work::default());
    let base = upload(
        &gpu,
        &mut renderer.cluster_pool,
        &mut renderer.mesh_upload_belt,
        0,
        vec![initial],
    )
    .unwrap()
    .pop()
    .unwrap();
    let mut patches = Overlay::default();
    let before = compare_frame(&mut gpu, &mut renderer, &world, &base, &patches, "initial");
    let triangles = renderer.stats.triangles;

    // 高处方块在相机视锥外，只有它投在地上的阴影可见。
    assert!(world.set_block(high, block::AIR).unwrap());
    patches.invalidate(&world, &[high]);
    let update = patches.build(&world);
    assert!(patches.publish(&gpu, &mut renderer, update));
    assert_eq!(patches.live[&SectionPos::new(2, 1, 1)].mesh.index_count, 0);
    let unshadowed = compare_frame(&mut gpu, &mut renderer, &world, &base, &patches, "shadow");
    assert_eq!(renderer.stats.triangles, triangles);
    assert_ne!(before, unshadowed);

    assert!(world.set_block(left, block::STONE).unwrap());
    patches.invalidate(&world, &[left]);
    let update = patches.build(&world);
    assert!(patches.publish(&gpu, &mut renderer, update));
    let changed = compare_frame(&mut gpu, &mut renderer, &world, &base, &patches, "added");
    assert_ne!(unshadowed, changed);

    // 同一对段在结果交回前又发生了新编辑。仅比较任务数量无法发现过期。
    assert!(world.set_block(left, block::AIR).unwrap());
    patches.invalidate(&world, &[left]);
    let old = patches.build(&world);
    for cell in [right, glass, water] {
        assert!(world.set_block(cell, block::AIR).unwrap());
    }
    patches.invalidate(&world, &[right, glass, water]);
    assert_eq!(old.1.len(), patches.dirty.len());
    let writes = renderer.cluster_pool.stats().writes;
    assert!(!patches.publish(&gpu, &mut renderer, old));
    assert_eq!(renderer.cluster_pool.stats().writes, writes);

    let previous = |overlay: &Overlay| {
        overlay
            .live
            .iter()
            .map(|(&pos, item)| (pos, item.mesh.vertex, item.mesh.index))
            .collect::<Vec<_>>()
    };
    let live = previous(&patches);
    let generation = renderer.geometry_generation;
    let frame = renderer.cluster_frame;
    let pool = &mut renderer.cluster_pool;
    pool.reclaim(frame);
    let stats = pool.stats();
    pool.fail_at_write = Some(stats.writes + 1);
    let update = patches.build(&world);
    assert!(!patches.publish(&gpu, &mut renderer, update));
    assert_eq!(previous(&patches), live);
    assert_eq!(renderer.geometry_generation, generation);
    assert_eq!(renderer.cluster_pool.stats().writes, stats.writes + 1);
    assert_eq!(
        renderer.cluster_pool.stats().vertices.retired_pending,
        stats.vertices.retired_pending + 1
    );
    let retry = patches.build(&world);
    assert!(patches.publish(&gpu, &mut renderer, retry));
    assert_eq!(renderer.geometry_generation, generation + 1);
    assert!(patches.dirty.is_empty());
    let cleared = compare_frame(&mut gpu, &mut renderer, &world, &base, &patches, "cleared");
    assert_ne!(changed, cleared);
    let pool = &mut renderer.cluster_pool;
    let frame = renderer.cluster_frame;
    for item in patches.live.into_values().chain([base]) {
        pool.retire_mesh(item.mesh, frame);
    }
    pool.reclaim(frame + 1);
    assert!(pool.stats().vertices.retired_pending > 0);
    pool.reclaim(frame + 2);
    assert_eq!(
        pool.stats().vertices.used_bytes + pool.stats().indices.used_bytes,
        0
    );
}
