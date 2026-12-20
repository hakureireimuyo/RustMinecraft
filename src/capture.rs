//! 无窗口离屏渲染：`minecraft capture` 输出单帧或往返飞行截图。
//!
//! 复用游戏里的世界生成、流式加载、网格与渲染器，只是把渲染目标换成内部纹理：
//! 1. 建离屏 GPU 上下文（无 surface）；
//! 2. 按世界参数生成或流式加载；等待 `--wait` 秒给远处区块留出加载时间；
//! 3. 渲染最后一帧，把纹理读回成 RGBA 并写成 PNG。

use std::time::{Duration, Instant};

use glam::Vec3;

use crate::app::{FrameBudget, STREAM_TIME_BUDGET, initial_camera};
use crate::camera::Camera;
use crate::config;
use crate::gpu::GpuContext;
use crate::launch::{Capture, Launch, Mode as LaunchMode};
use crate::render::{Renderer, RendererOptions};
use crate::ui::UiFrame;
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::terrain::WORLD_SEED;

const STABLE_FRAMES: u32 = 10;
const FLIGHT_FPS: u32 = 60;

fn save_frame(renderer: &Renderer, gpu: &GpuContext, path: &std::path::Path) -> Result<(), String> {
    let (width, height, pixels) = renderer.read_capture(gpu)?;
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    image::save_buffer(
        path,
        &pixels,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|err| format!("写入 {} 失败: {err}", path.display()))
}

#[derive(Default)]
struct FrameStability {
    generation: Option<u64>,
    frames: u32,
}

impl FrameStability {
    fn observe(&mut self, coverage: &crate::render::FrameCoverage, ready: bool) -> bool {
        if self.generation != Some(coverage.generation) {
            self.generation = Some(coverage.generation);
            self.frames = 0;
        }
        if ready && coverage.complete() {
            self.frames += 1;
        } else {
            self.frames = 0;
        }
        self.frames >= STABLE_FRAMES
    }
}

pub fn render(launch: Launch, capture: Capture) -> Result<(), String> {
    let settings = config::load_settings(config::SETTINGS_FILE.as_ref());
    let kind = launch.map.clone().unwrap_or_else(|| {
        if settings.generation_lod {
            crate::world::MapKind::GenerationLod
        } else {
            crate::world::MapKind::Natural
        }
    });
    let natural = kind.scene().is_none();
    let preview = match launch.mode {
        LaunchMode::Play => None,
        LaunchMode::Preview(profile) => Some(profile),
    };
    let seed = launch
        .seed
        .or(preview.and_then(|profile| profile.seed))
        .unwrap_or_else(|| {
            if preview.is_some() && natural {
                getrandom::u32().unwrap_or(WORLD_SEED)
            } else {
                WORLD_SEED
            }
        });

    let mut gpu = GpuContext::headless(capture.size.0, capture.size.1);
    let materials = load_materials()?;
    let mut renderer = Renderer::new(
        &gpu,
        materials,
        &settings,
        RendererOptions {
            preview: preview.is_some(),
            greedy: config::greedy(),
            post: capture.post && config::post(),
            terrain_seed: seed,
            cloud_debug: config::cloud_debug(),
        },
    );
    let (width, height) = gpu.size();
    renderer.enable_capture(&gpu, width, height);
    // 截图时刻固定，不随 --wait 的加载时间漂移。
    if let Some(seconds) = capture.time {
        renderer.set_time(seconds);
    }
    renderer.freeze_time(true);

    let mut terrain = config::terrain(seed).with_height(usize::from(launch.height));
    match launch.biome {
        crate::launch::BiomeOverride::Default => {}
        crate::launch::BiomeOverride::Clear => terrain = terrain.with_biome(None),
        crate::launch::BiomeOverride::Force(biome) => terrain = terrain.with_biome(Some(biome)),
    }
    let mut world = match preview {
        Some(profile) => World::preview(terrain, kind.clone(), profile),
        None => match &launch.world {
            Some(name) => match kind.algorithm().map(|algorithm| {
                let key = crate::world::CacheKey::from_terrain(&terrain, algorithm);
                crate::world::ChunkStore::open(name, key)
            }) {
                Some(Ok(store)) => World::with_store(terrain, kind.clone(), store),
                Some(Err(err)) => {
                    log::warn!("地形缓存不可用，改为每次重新生成: {err}");
                    World::with_map(terrain, kind.clone())
                }
                None => World::with_map(terrain, kind.clone()),
            },
            None => World::with_map(terrain, kind.clone()),
        },
    };
    let mut camera = initial_camera(&kind, preview, &world);
    if let Some(spec) = capture.camera {
        camera = Camera::new(
            Vec3::from_array(spec.position),
            spec.yaw_degrees.to_radians(),
            spec.pitch_degrees.to_radians(),
        );
    }
    let far_radius = crate::config::far_radius_blocks().unwrap_or_else(|| {
        crate::world::terrain::tile::far_view_radius_blocks(renderer.layout().distance_blocks())
    });
    if let Some(profile) = preview {
        renderer.bake_preview(&gpu, &world, profile.size, camera.position);
    } else {
        camera.zfar = renderer.layout().zfar_blocks(world.height()).max(
            crate::world::terrain::tile::far_zfar_blocks(far_radius, world.height()),
        );
    }

    log::info!(
        "capture: 地图={} 种子={seed} 模式={} {}x{} 等待={:.1}s",
        kind.name(),
        if preview.is_some() { "preview" } else { "play" },
        width,
        height,
        capture.wait
    );

    let layout = settings.layout();
    let deadline = Instant::now() + Duration::from_secs_f32(capture.wait.max(0.0));
    let capture_started = Instant::now();
    let mut gpu_totals = [0.0f64; crate::render::timing::SPANS];
    let mut gpu_counts = [0u32; crate::render::timing::SPANS];
    let mut cloud_report = crate::render::cloud::CloudStats::default();
    let mut cloud_shadow_rebuilds = 0u32;
    let mut frames = 0u32;
    let mut stability = FrameStability::default();
    let mut frame_complete = false;
    let mut converged = preview.is_some();
    let mut submit_samples = Vec::new();
    let mut previous_frame = Instant::now();
    let start_x = camera.position.x;
    let turn = u32::from(capture.flight_x.unwrap_or(0)) * FLIGHT_FPS;
    let mut flight_frame = 0;
    loop {
        if flight_frame > 0 {
            let offset = flight_frame.min(2 * turn - flight_frame);
            camera.position.x = start_x + offset as f32 * 64.0 / FLIGHT_FPS as f32;
        }
        renderer.update_weather(&gpu.queue, &world, camera.position);
        if preview.is_some() {
            renderer.update_preview(&gpu, &world, camera.position);
        } else {
            let center = chunk_at(&camera);
            let started = Instant::now();
            let budget = FrameBudget::for_elapsed((started - previous_frame).as_secs_f32());
            previous_frame = started;
            let refined = world.advance_stream(
                center,
                layout.detail_blocks(),
                layout.distance_blocks(),
                budget.full,
                budget.surface,
                started + STREAM_TIME_BUDGET,
            );
            renderer.update(
                &gpu,
                &world,
                &refined,
                center,
                budget.mesh,
                layout.detail_blocks(),
                layout.distance_blocks(),
            );
            renderer.update_tiles(&gpu, &mut world, &camera, far_radius);
            let (detail, summary) = crate::render::vegetation::view_radii(
                layout.distance_blocks(),
                far_radius,
                renderer
                    .aerial_perspective()
                    .map_or(f32::INFINITY, |value| value.visibility),
            );
            world.vegetation_mut().advance_view(
                crate::world::vegetation::WorldXZ::new(camera.position.x, camera.position.z),
                detail,
                summary,
                Instant::now() + Duration::from_millis(6),
            );
        }
        let vegetation_plan = crate::render::vegetation::plan_view(
            camera.position,
            world
                .vegetation()
                .published_instances()
                .flat_map(|(_, instances)| instances.iter()),
            world.vegetation().summaries().map(|(_, summary)| summary),
            |x, z| world.ground_height_at(x, z),
        );
        renderer.update_vegetation(&gpu, &vegetation_plan);
        let submit_started = Instant::now();
        renderer.render(&mut gpu, &camera, UiFrame::default());
        submit_samples.push(submit_started.elapsed().as_secs_f32() * 1000.0);
        for (index, value) in renderer.stats.gpu_ms.iter().enumerate() {
            if *value >= 0.0 {
                gpu_totals[index] += f64::from(*value);
                gpu_counts[index] += 1;
            }
        }
        let clouds = renderer.stats.clouds;
        cloud_report.clusters = clouds.clusters;
        cloud_report.tower_clusters = clouds.tower_clusters;
        cloud_report.bank_clusters = clouds.bank_clusters;
        cloud_report.draw_clusters = clouds.draw_clusters;
        cloud_report.draw_boxes = clouds.draw_boxes;
        cloud_report.draw_detailed = clouds.draw_detailed;
        cloud_report.draw_merged = clouds.draw_merged;
        cloud_report.draw_coarse = clouds.draw_coarse;
        cloud_report.backdrop_enabled = clouds.backdrop_enabled;
        cloud_report.upload_bytes = clouds.upload_bytes;
        cloud_report.field_rebuild_ms += clouds.field_rebuild_ms;
        if clouds.shadow_rebuilds > 0 {
            cloud_shadow_rebuilds += clouds.shadow_rebuilds;
            cloud_report.shadow_boxes = clouds.shadow_boxes;
            cloud_report.shadow_ray_tests = clouds.shadow_ray_tests;
            cloud_report.shadow_ray_hits = clouds.shadow_ray_hits;
            cloud_report.shadow_rebuild_ms += clouds.shadow_rebuild_ms;
        }
        frames += 1;
        if flight_frame == 0 && capture.converge_frame {
            let ready = preview.is_some()
                || (world.pending_count() == 0
                    && world.vegetation().pending_count() == 0
                    && world.vegetation().active_count() == 0
                    && world.tile_scheduler().convergence_status(0).converged
                    && renderer.tile_neighbors_settled());
            let expired = Instant::now() >= deadline;
            if ready || expired {
                let coverage = renderer.frame_coverage(&world, chunk_at(&camera), preview);
                frame_complete = stability.observe(&coverage, ready) && Instant::now() <= deadline;
                if frame_complete || expired || Instant::now() >= deadline {
                    log::info!(
                        "capture 完整画面: converged={} stable={}/{} drawable_blocks={} empty_blocks={} missing_blocks={} pending_mesh={} pending_upload={}",
                        frame_complete,
                        stability.frames,
                        STABLE_FRAMES,
                        coverage.drawable,
                        coverage.empty,
                        coverage.missing,
                        coverage.pending_mesh,
                        coverage.pending_upload
                    );
                    if !frame_complete {
                        break;
                    }
                } else {
                    continue;
                }
            } else {
                stability.frames = 0;
                continue;
            }
        } else if flight_frame == 0 && capture.converge && preview.is_none() {
            if frames >= 2
                && world.tile_scheduler().convergence_status(0).converged
                && renderer.tile_neighbors_settled()
            {
                converged = true;
            } else if frames >= 2 && Instant::now() >= deadline {
                break;
            } else {
                continue;
            }
        } else if flight_frame == 0 && (frames < 2 || Instant::now() < deadline) {
            continue;
        }
        if turn > 0 && flight_frame % FLIGHT_FPS == 0 {
            let second = flight_frame / FLIGHT_FPS;
            if flight_frame < 2 * turn {
                let path = capture.path.with_extension(format!("{second:04}.png"));
                save_frame(&renderer, &gpu, &path)?;
            }
            let coverage = renderer.frame_coverage(&world, chunk_at(&camera), preview);
            log::info!(
                "flight t={second} x={} missing_blocks={} pending_mesh={} pending_upload={}",
                camera.position.x,
                coverage.missing,
                coverage.pending_mesh,
                coverage.pending_upload
            );
        }
        if flight_frame == 2 * turn {
            break;
        }
        flight_frame += 1;
    }

    let stats = renderer.stats;
    let capture_seconds = capture_started.elapsed().as_secs_f32();
    submit_samples.sort_by(f32::total_cmp);
    let submit_p95 = if submit_samples.is_empty() {
        0.0
    } else {
        let rank = ((0.95 * submit_samples.len() as f32).ceil() as usize)
            .saturating_sub(1)
            .min(submit_samples.len() - 1);
        submit_samples[rank]
    };
    log::info!(
        "capture submit: draws={} binds={} cull_ms={:.2} submit_p95_ms={:.2}",
        stats.draws,
        stats.binds,
        stats.cull_ms,
        submit_p95,
    );
    let gpu_ms = std::array::from_fn::<_, { crate::render::timing::SPANS }, _>(|index| {
        if gpu_counts[index] == 0 {
            -1.0
        } else {
            (gpu_totals[index] / f64::from(gpu_counts[index])) as f32
        }
    });
    log::info!(
        "capture perf: frames={} seconds={:.3} fps={:.1} gpu_shadow_ms={:.3} gpu_sky_ms={:.3} gpu_main_ms={:.3} gpu_post_ms={:.3} gpu_total_ms={:.3}",
        frames,
        capture_seconds,
        frames as f32 / capture_seconds.max(0.001),
        gpu_ms[0],
        gpu_ms[1],
        gpu_ms[2],
        gpu_ms[3],
        gpu_ms.iter().filter(|value| **value >= 0.0).sum::<f32>(),
    );
    cloud_report.shadow_rebuilds = cloud_shadow_rebuilds;
    log::info!(
        "capture clouds: clusters={} (tower={} bank={}) backdrop={} draw_clusters={} boxes={} lod=[detailed={} merged={} coarse={}] shadow_rebuilds={} last_shadow_boxes={} last_shadow_rays={} last_shadow_hits={} field_total_ms={:.3} shadow_total_ms={:.3} instance_bytes={}",
        cloud_report.clusters,
        cloud_report.tower_clusters,
        cloud_report.bank_clusters,
        cloud_report.backdrop_enabled,
        cloud_report.draw_clusters,
        cloud_report.draw_boxes,
        cloud_report.draw_detailed,
        cloud_report.draw_merged,
        cloud_report.draw_coarse,
        cloud_report.shadow_rebuilds,
        cloud_report.shadow_boxes,
        cloud_report.shadow_ray_tests,
        cloud_report.shadow_ray_hits,
        cloud_report.field_rebuild_ms,
        cloud_report.shadow_rebuild_ms,
        cloud_report.upload_bytes,
    );
    log::info!(
        "capture veg: instances={} draws={} upload_bytes={} coverage_tiles={} macro_tiles={} pending={} active={} summaries={} instance_tiles={}",
        stats.vegetation_instances,
        stats.vegetation_draws,
        stats.vegetation_upload_bytes,
        stats.vegetation_coverage_tiles,
        stats.vegetation_macro_tiles,
        world.vegetation().pending_count(),
        world.vegetation().active_count(),
        world.vegetation().summaries().count(),
        world.vegetation().published_instances().count(),
    );
    let (cluster_pool, tile_pool) = renderer.pool_stats();
    log::info!(
        "capture pools: cluster used={} peak={} frag={:.3} pages={} | tile used={} peak={} frag={:.3} pages={}",
        cluster_pool.vertices.used_bytes + cluster_pool.indices.used_bytes,
        cluster_pool.vertices.peak_used_bytes + cluster_pool.indices.peak_used_bytes,
        cluster_pool
            .vertices
            .fragmentation
            .max(cluster_pool.indices.fragmentation),
        cluster_pool.vertices.page_count + cluster_pool.indices.page_count,
        tile_pool.vertices.used_bytes + tile_pool.indices.used_bytes,
        tile_pool.vertices.peak_used_bytes + tile_pool.indices.peak_used_bytes,
        tile_pool
            .vertices
            .fragmentation
            .max(tile_pool.indices.fragmentation),
        tile_pool.vertices.page_count + tile_pool.indices.page_count,
    );
    let tiles = world.tile_scheduler();
    log::info!(
        "capture: chunks={} full={} surface={} pending={} far_tiles={} tile_cache={} tile_pending={} tile_active={} tile_stale={}",
        world.loaded_count(),
        world.full_count(),
        world.surface_count(),
        world.pending_count(),
        stats.far_tiles,
        tiles.published_len(),
        tiles.pending_count(),
        tiles.active_count(),
        tiles.dropped_stale(),
    );
    let convergence = if preview.is_none() {
        let status = tiles.convergence_status(16);
        if flight_frame == 0 {
            converged = status.converged;
        }
        log::info!(
            "capture 收敛: converged={} desired={} ready={} pending={} active={} coarse={:.3} target={:.3} max_error_blocks={} missing_summary={} missing_children={} rejected_budget={} unfinished={:?}",
            status.converged,
            status.desired,
            status.ready,
            status.pending,
            status.active,
            status.coarse_coverage,
            status.target_coverage,
            status.max_error_blocks,
            status.missing_summary,
            status.missing_children,
            status.rejected_budget,
            status.unfinished,
        );
        Some(status)
    } else {
        None
    };
    save_frame(&renderer, &gpu, &capture.path)?;
    println!(
        "已写出 {}（{width}x{height}，{frames} 帧）",
        capture.path.display()
    );
    if capture.converge_frame && !frame_complete {
        return Err(format!(
            "capture 在 {:.1}s 内未达到完整画面收敛条件，稳定帧 {}/{STABLE_FRAMES}",
            capture.wait, stability.frames
        ));
    }
    if capture.converge && !converged {
        let summary = convergence.map_or_else(
            || "无远景瓦片状态".to_string(),
            |status| {
                format!(
                    "pending={} active={} coarse={:.3} target={:.3} unfinished={:?}",
                    status.pending,
                    status.active,
                    status.coarse_coverage,
                    status.target_coverage,
                    status.unfinished
                )
            },
        );
        return Err(format!(
            "capture 在 {:.1}s 内未收敛：{summary}",
            capture.wait.max(0.0)
        ));
    }
    Ok(())
}

fn load_materials() -> Result<crate::texture::MaterialLibrary, String> {
    let blocks: Vec<&'static str> = crate::world::block::names().collect();
    crate::texture::MaterialLibrary::load(
        &blocks,
        &crate::assets::root_for("pbr"),
        config::resource_pack().as_deref(),
    )
    .map_err(|err| format!("加载 PBR v2 材质失败: {err}"))
}

fn chunk_at(camera: &Camera) -> ChunkPos {
    ChunkPos::from_block(
        camera.position.x.floor() as i32,
        camera.position.z.floor() as i32,
    )
}

#[test]
fn frame_convergence_requires_consecutive_ready_frames_with_same_geometry() {
    let mut stability = FrameStability::default();
    let mut coverage = crate::render::FrameCoverage {
        drawable: 4096,
        ..Default::default()
    };
    for _ in 1..STABLE_FRAMES {
        assert!(!stability.observe(&coverage, true));
    }
    coverage.generation += 1;
    assert!(!stability.observe(&coverage, true));
    coverage.pending_upload = 1;
    assert!(!stability.observe(&coverage, true));
    coverage.pending_upload = 0;
    coverage.missing = 1024;
    assert!(!stability.observe(&coverage, true));
    coverage.missing = 0;
    assert!(!stability.observe(&coverage, false));
    for _ in 1..STABLE_FRAMES {
        assert!(!stability.observe(&coverage, true));
    }
    assert!(stability.observe(&coverage, true));
}
