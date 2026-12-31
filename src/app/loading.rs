//! 进图期间仅让加载页和当前阶段的任务前进。完整首帧提交成功后再交给玩法循环。
use super::{
    App, Camera, FrameBudget, GpuContext, Launch, Renderer, Settings, World, chunk_of,
    update_view_distance,
};
use crate::ui::loading::LoadingView;
use std::time::{Duration, Instant};

const LOADING_STREAM_TIME_BUDGET: Duration = Duration::from_millis(12);
const MIN_LOADING_DURATION: f32 = 0.35;
const ANIMATION_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug)]
enum Phase {
    Cover(Launch),
    Terrain,
    Meshes,
    Distant,
    FirstFrame,
}

pub(super) struct LoadingState {
    pub(super) title: String,
    phase: Phase,
    started: Instant,
    last_present: Option<Instant>,
    last_report: Instant,
    status: &'static str,
    progress: f32,
}

impl LoadingState {
    pub(super) fn new(launch: Launch) -> Self {
        let now = Instant::now();
        Self {
            title: launch
                .world
                .clone()
                .unwrap_or_else(|| "TEMPORARY WORLD".into()),
            phase: Phase::Cover(launch),
            started: now,
            last_present: None,
            last_report: now,
            status: "OPENING WORLD",
            progress: 0.0,
        }
    }

    pub(super) fn take_launch(&mut self) -> Launch {
        let Phase::Cover(launch) = std::mem::replace(&mut self.phase, Phase::Terrain) else {
            unreachable!("世界已经打开");
        };
        self.status = "LOADING TERRAIN";
        launch
    }

    pub(super) fn view(&self) -> LoadingView<'_> {
        LoadingView {
            title: &self.title,
            status: self.status,
            progress: self.progress,
            elapsed: self.started.elapsed().as_secs_f32(),
        }
    }

    fn report(&mut self, status: &'static str, progress: f32, world: &World) {
        // 四叉树会随摘要到达产生新需求，进度条只前进，放行条件独立检查。
        self.progress = self.progress.max(progress);
        if self.status != status || self.last_report.elapsed() >= Duration::from_secs(1) {
            let tiles = world.tile_scheduler();
            log::info!(
                "加载 {:.0}% | {status} | 地形 {} 待办 {} | LOD {} 待办 {} | 植被待办 {}",
                self.progress * 100.0,
                world.loaded_count(),
                world.pending_count(),
                tiles.published_len(),
                tiles.pending_count(),
                world.vegetation().pending_count()
            );
            self.last_report = Instant::now();
        }
        self.status = status;
    }

    pub(super) fn advance_terrain(
        &mut self,
        world: &mut World,
        camera: &Camera,
        settings: &Settings,
    ) -> Result<bool, String> {
        let center = chunk_of(camera);
        let budget = FrameBudget::for_loading();
        // 完整页优先，随后补齐外圈地表。此时还没有任何旧网格需要精化通知。
        world.advance_stream(
            center,
            settings.detail_blocks(),
            settings.distance_blocks(),
            budget.full,
            budget.surface,
            Instant::now() + LOADING_STREAM_TIME_BUDGET,
        );
        if let Some(error) = world.storage_error.take() {
            return Err(error);
        }
        let stream = world.stream_stats();
        let (full, required) = world.full_region_progress(center, settings.detail_blocks());
        let loaded = world.loaded_count();
        let total = loaded + world.pending_count();
        let progress = 0.25 * full as f32 / required.max(1) as f32
            + 0.20 * loaded.saturating_sub(full) as f32
                / total.saturating_sub(required).max(1) as f32;
        let status = if full < required {
            if stream.cache_hits > stream.cache_misses {
                "READING SAVED TERRAIN"
            } else {
                "GENERATING TERRAIN"
            }
        } else if world.pending_count() != 0 {
            "LOADING SURFACE"
        } else if stream.io_in_flight != 0 || stream.in_flight != 0 {
            "SAVING TERRAIN"
        } else {
            self.phase = Phase::Meshes;
            self.report("PREPARING RENDERER", 0.45, world);
            return Ok(true);
        };
        self.report(status, progress, world);
        Ok(false)
    }

    pub(super) fn advance_scene(
        &mut self,
        world: &mut World,
        camera: &mut Camera,
        renderer: &mut Renderer,
        gpu: &mut GpuContext,
    ) -> Result<bool, String> {
        let center = chunk_of(camera);
        let layout = renderer.layout();
        let far = update_view_distance(camera, layout, world.height());
        let (detail, distance) = (layout.detail_blocks(), layout.distance_blocks());
        renderer.update_environment(world, camera.position);
        renderer.advance_vegetation(world, camera.position, far);

        // 近景占用范围稳定后再展开远景树，避免为即将被接管的区块反复生成瓦片。
        if matches!(self.phase, Phase::Meshes) {
            renderer.update(
                gpu,
                world,
                &[],
                center,
                FrameBudget::for_loading().mesh,
                detail,
                distance,
            );
            if !renderer.near_meshes_settled() {
                let radius = crate::lod::near_cluster_coverage_blocks(distance) as i32;
                let (ready, total) = renderer.cluster_region_progress(center, radius);
                self.report(
                    "BUILDING MESHES",
                    0.45 + 0.2 * ready as f32 / total.max(1) as f32,
                    world,
                );
                return Ok(false);
            }
            self.phase = Phase::Distant;
        }
        // 即使上一帧已经就绪，也重新套用当前窗口尺寸和可见度，避免 resize 后用旧选档放行。
        renderer.update_tiles(gpu, world, camera, far);
        if let Some(error) = world.tile_scheduler_mut().storage_error.take() {
            return Err(error);
        }
        let tiles = world.tile_scheduler();
        if !renderer.frame_resources_ready(world) {
            self.phase = Phase::Distant;
            let ready = tiles.published_len();
            let total = ready + tiles.pending_count();
            let status = if tiles.pending_count() > 0 || tiles.active_count() > 0 {
                "LOADING DISTANT TERRAIN"
            } else if !renderer.tile_neighbors_settled() {
                "JOINING TERRAIN EDGES"
            } else {
                "PREPARING SCENE"
            };
            self.report(
                status,
                0.65 + 0.30 * ready as f32 / total.max(1) as f32,
                world,
            );
            return Ok(false);
        }

        let lod = tiles.convergence_status(0);
        let coverage = renderer.frame_coverage(world, center);
        if !lod.settled || !coverage.complete() {
            // 此处请求、延迟接缝和重试队列都已清空，继续等待无法修补缺口。
            return Err(format!("首帧覆盖不完整: {coverage:?}, LOD {lod:?}"));
        }
        if !matches!(self.phase, Phase::FirstFrame) {
            if let Some(plan) = renderer.prepare_vegetation(world, camera.position) {
                renderer.update_vegetation(gpu, &plan);
            }
            self.phase = Phase::FirstFrame;
            self.report("DRAWING FIRST FRAME", 0.99, world);
            return Ok(false);
        }
        if self.started.elapsed().as_secs_f32() < MIN_LOADING_DURATION
            || !renderer.render(gpu, camera, Default::default())
        {
            return Ok(false);
        }
        // 只在完整首帧等待一次 GPU，涵盖先前排队的几何上传和该帧的太阳级联。
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("等待世界首帧失败: {e}"))?;
        log::info!(
            "首帧就绪 | LOD {}/{} 预算回退 {} | 覆盖 {coverage:?}",
            lod.ready,
            lod.desired,
            lod.rejected_budget
        );
        Ok(true)
    }
}

impl App {
    pub(super) fn redraw_loading(&mut self) -> Result<(), String> {
        let (Some(loading), Some(graphics)) = (&mut self.loading, &mut self.graphics) else {
            return Ok(());
        };
        // 建网和数据库读取每批都有并发上限。两次动画刷新之间继续收取结果，
        // 避免每派发一批任务就等待一次交换链的垂直同步。
        if loading
            .last_present
            .is_none_or(|at| at.elapsed() >= ANIMATION_INTERVAL)
            && crate::render::frontend::render_loading(
                &mut graphics.gpu,
                &mut graphics.menu_hud,
                loading.view(),
            )
        {
            loading.last_present = Some(Instant::now());
        }
        match loading.phase {
            Phase::Cover(_) => {
                if loading.last_present.is_some() {
                    self.open_pending_world()?;
                }
            }
            Phase::Terrain => {
                if loading.advance_terrain(&mut self.world, &self.camera, &self.settings)? {
                    self.create_renderer();
                }
            }
            Phase::Meshes | Phase::Distant | Phase::FirstFrame => {
                let renderer = graphics.renderer.as_mut().expect("地形完成后创建渲染器");
                if loading.advance_scene(
                    &mut self.world,
                    &mut self.camera,
                    renderer,
                    &mut graphics.gpu,
                )? {
                    renderer.set_clock_running(true);
                    log::info!(
                        "世界加载完成：{} | {:.2}s",
                        loading.title,
                        loading.view().elapsed
                    );
                    self.loading = None;
                    self.last_frame = Instant::now();
                    self.last_time_save = self.last_frame;
                    self.fps = 0.0;
                    self.set_grab(true);
                    if let Some(graphics) = &self.graphics {
                        graphics.window.set_title(&self.window_title());
                    }
                }
            }
        }
        Ok(())
    }
}
