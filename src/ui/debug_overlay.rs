//! F3 调试面板与地形预览提示文字。
//!
//! 字体只支持大写字母，所以所有标签全用大写。这里只做"状态 → 字符串"的拼装，
//! 不读也不改任何游戏状态。

use crate::camera::Camera;
use crate::lod::LodLayout;
use crate::render::RenderStats;
use crate::world::World;
use crate::world::coords::ChunkPos;

/// 一帧调试面板需要的只读快照。
pub struct DebugInfo<'a> {
    pub fps: f32,
    pub camera: &'a Camera,
    pub cam_chunk: ChunkPos,
    pub world: &'a World,
    pub stats: RenderStats,
    pub layout: &'a LodLayout,
    pub vsync: bool,
    pub enhanced_lighting: bool,
    pub mode: &'a str,
    pub sky: &'a str,
    pub free_view: bool,
    pub movement: &'a str,
    pub cpu: &'a str,
    pub gpu: &'a str,
}

pub fn build(info: DebugInfo<'_>) -> String {
    let DebugInfo {
        fps,
        camera,
        cam_chunk,
        world,
        stats,
        layout,
        vsync,
        enhanced_lighting,
        mode,
        sky,
        free_view,
        movement,
        cpu,
        gpu,
    } = info;
    let fog = if enhanced_lighting {
        let (start, end) = layout.fog_blocks();
        format!("{start:.0}-{end:.0} M")
    } else {
        "OFF".to_owned()
    };
    let p = camera.position;
    let frame_ms = if fps > 0.0 { 1000.0 / fps } else { 0.0 };

    // 驱动不支持时间戳时显示 N/A，而不是误导性的 0。
    let gpu_ms = |i: usize| -> String {
        match stats.gpu_ms.get(i).copied().unwrap_or(-1.0) {
            ms if ms >= 0.0 => format!("{ms:.2}"),
            _ => "N/A".into(),
        }
    };

    format!(
        "FPS {:.0} ({:.1} MS)  VSYNC {}\n\
         CPU {cpu}\n\
         GPU {gpu}\n\
         GPU SHADOW {} SKY {} MAIN {} POST {} HIZ {} HUD {} MS\n\
         MODE {}\n\
         {}\n\
         VIEW {}   SPACE JUMP / DEPLOY   DOUBLE SPACE FLY   A/D ROLL   RMB BOOST\n\
         XYZ {:.1} / {:.1} / {:.1}\n\
         CHUNK {} / {}\n\
         YAW {:.0} PITCH {:.0}\n\
         DETAIL {}CH/{}B  LOAD {}CH/{}B  ZFAR {:.0}\n\
         LOD {}  FOG {fog}\n\
         CHUNKS {} (FULL {} / SURF {}) {:.0} MB\n\
         PENDING {}  CLUSTERS {}  DRAWN {}  DRAW {}  BIND {}  CULLED {}\n\
         FAR TILES {}  TILE CACHE {}  TILE PENDING {}  TILE ACTIVE {}  TILE STALE {}\n\
         OCCLUDED CELLS {} / {} IN VIEW   CULL {:.2} MS   HIZ {:.2} MS\n\
         TRIS {}\n\
         ESC SETTINGS   M MODE   V VSYNC   F4 FREE VIEW   T COMMANDS",
        fps,
        frame_ms,
        if vsync { "ON" } else { "OFF" },
        gpu_ms(0),
        gpu_ms(1),
        gpu_ms(2),
        gpu_ms(3),
        gpu_ms(4),
        gpu_ms(5),
        mode,
        sky,
        if free_view { "FREE / SNAPSHOT" } else { movement },
        p.x,
        p.y,
        p.z,
        cam_chunk.x,
        cam_chunk.z,
        camera.yaw.to_degrees(),
        camera.pitch.to_degrees(),
        layout.detail_chunks(),
        layout.detail_blocks(),
        layout.distance_chunks(),
        layout.distance_blocks(),
        camera.zfar,
        layout.summary(),
        world.loaded_count(),
        world.full_count(),
        world.surface_count(),
        world.memory_bytes() as f64 / (1024.0 * 1024.0),
        world.pending_count(),
        stats.clusters,
        stats.drawn,
        stats.draws,
        stats.binds,
        stats.culled,
        stats.far_tiles,
        world.tile_scheduler().published_len(),
        world.tile_scheduler().pending_count(),
        world.tile_scheduler().active_count(),
        world.tile_scheduler().dropped_stale(),
        stats.occluded_cells,
        stats.in_view_cells,
        stats.cull_ms,
        stats.hiz_ms,
        stats.triangles,
    )
}

/// 地形预览（无玩家）时的操作提示。
pub fn preview_hint(seed: u32, blocks: i32, generation: usize) -> String {
    format!(
        "TERRAIN PREVIEW  |  SEED {seed}  |  SIZE {blocks}  |  GEN STEP {generation}  |  AUTO MESH LOD\n\
         WASD / ARROWS MOVE   HOLD FOR SPEED   SPACE / SHIFT UP / DOWN\n\
         R RANDOM SEED   CLICK LOOK   ESC RELEASE   HOME RESET   F3 HIDE   T COMMANDS"
    )
}
