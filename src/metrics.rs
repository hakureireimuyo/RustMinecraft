//! 每秒一行的性能日志，用于横向比较各项优化。
//!
//! 每帧只做几次加法；跨过一秒才落盘一行，所以对帧时间的影响可以忽略。
//! 每行同时记录当时的开关状态（Hi-Z、阴影、生成 LOD、视距……），
//! 这样同一份 CSV 里可以直接按配置分组，而不需要记住什么时候切过开关。
//!
//! 用 `MC_STAGE=<标签>` 给整次运行打标，方便把「未开 Hi-Z」「开 Hi-Z」
//! 这类对照实验写在同一个目录里再按 stage 列筛选。

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::render::timing::SPANS;

/// 每帧都要累加的廉价计数
#[derive(Default, Clone, Copy)]
pub struct Frame {
    pub frame_ms: f32,
    pub stream_ms: f32,
    pub mesh_ms: f32,
    pub mesh_build_ms: f32,
    pub upload_ms: f32,
    pub render_ms: f32,
    pub cull_ms: f32,
    pub hiz_ms: f32,
    /// 各 pass 的 GPU 耗时（毫秒，-1 = 驱动不支持或该 pass 本帧未运行）
    pub gpu: [f32; SPANS],
    pub triangles: u32,
    pub drawn_vertices: u32,
    pub draws: u32,
    pub drawn: u32,
    pub culled: u32,
    pub occluded_cells: u32,
    pub in_view_cells: u32,
}

/// 一秒聚合后的完整一行。几何总量由调用方在落盘时才统计，避免每帧遍历所有聚簇。
/// 帧时间等每帧量已经由 `Acc` 聚合，所以这里只放「每秒查一次也不贵」的字段。
pub struct Row {
    pub quads: u64,
    pub faces: u64,
    pub holes: u64,
    pub vertices: u64,
    pub indices: u64,
    /// 各 LOD 步长下的聚簇数，如 `1x12 2x8`
    pub lod: String,
    pub clusters: u32,
    pub mode: &'static str,
    pub hiz: bool,
    pub shadows: bool,
    pub vsync: bool,
    pub generation_lod: bool,
    pub detail: i32,
    pub distance: i32,
    pub loaded: u32,
    pub full: u32,
    pub surface: u32,
    pub pending: u32,
    pub memory_mb: f32,
    pub pos: [f32; 3],
    pub chunk: [i32; 2],
}

/// 一行 CSV 的输入：渲染统计 + 世界状态 + 当前配置。
pub struct RowInput {
    pub totals: crate::render::GeometryTotals,
    pub stats: crate::render::RenderStats,
    pub mode: &'static str,
    pub hiz: bool,
    pub shadows: bool,
    pub vsync: bool,
    pub generation_lod: bool,
    pub detail: i32,
    pub distance: i32,
    pub loaded: u32,
    pub full: u32,
    pub surface: u32,
    pub pending: u32,
    pub memory_mb: f32,
    pub pos: [f32; 3],
    pub chunk: [i32; 2],
}

impl Row {
    /// 把一秒内的一次采样整理成 CSV 行。
    pub fn capture(input: RowInput) -> Self {
        Self {
            quads: input.totals.quads,
            faces: input.totals.faces,
            holes: input.totals.holes,
            vertices: input.totals.vertices,
            indices: input.totals.indices,
            lod: input.totals.lod_summary(),
            clusters: input.stats.clusters as u32,
            mode: input.mode,
            hiz: input.hiz,
            shadows: input.shadows,
            vsync: input.vsync,
            generation_lod: input.generation_lod,
            detail: input.detail,
            distance: input.distance,
            loaded: input.loaded,
            full: input.full,
            surface: input.surface,
            pending: input.pending,
            memory_mb: input.memory_mb,
            pos: input.pos,
            chunk: input.chunk,
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Acc {
    frames: u32,
    frame_sum: f64,
    frame_max: f32,
    stream: f64,
    mesh: f64,
    render: f64,
    cull: f64,
    mesh_build: f64,
    upload: f64,
    drawn_vertices: f64,
    triangles: f64,
    draws: f64,
    drawn: f64,
    culled: f64,
    occluded: f64,
    in_view: f64,
    hiz: f32,
    gpu_sum: [f64; SPANS],
    gpu_count: [u32; SPANS],
}

impl Acc {
    fn fps(&self) -> f32 {
        if self.frame_sum > 0.0 {
            (1000.0 * self.frames as f64 / self.frame_sum) as f32
        } else {
            0.0
        }
    }

    fn gpu_ms(&self, i: usize) -> Option<f32> {
        (self.gpu_count[i] > 0).then(|| (self.gpu_sum[i] / self.gpu_count[i] as f64) as f32)
    }

    fn gpu_total(&self) -> Option<f32> {
        (0..SPANS)
            .filter_map(|i| self.gpu_ms(i))
            .reduce(|a, b| a + b)
    }
}

pub struct TrendPoint {
    pub at: Instant,
    pub fps: f32,
    pub gpu_ms: Option<f32>,
    pub chunks: u32,
    pub memory_mb: f32,
}

pub struct Trends {
    pub points: VecDeque<TrendPoint>,
    last: Instant,
    acc: Acc,
}

impl Default for Trends {
    fn default() -> Self {
        Self {
            points: VecDeque::new(),
            last: Instant::now(),
            acc: Acc::default(),
        }
    }
}

pub struct Metrics {
    writer: BufWriter<File>,
    path: PathBuf,
    stage: String,
    start: Instant,
    rows: u64,
}

impl Metrics {
    /// 在 `dir` 下新建一份 CSV。目录不存在时自动创建。
    pub fn create(dir: &Path, cpu: &str, gpu: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let path = dir.join(format!("run-{now}.csv"));
        let mut writer = BufWriter::new(File::create(&path)?);
        let stage = crate::config::metrics_stage();
        writeln!(writer, "# cpu={cpu}")?;
        writeln!(writer, "# gpu={gpu}")?;
        writeln!(writer, "# started={}", iso8601(now))?;
        writeln!(writer, "{}", Self::HEADER)?;
        writer.flush()?;
        Ok(Self {
            writer,
            path,
            stage,
            start: Instant::now(),
            rows: 0,
        })
    }

    const HEADER: &'static str = "time,elapsed_s,stage,mode,hiz,shadows,vsync,gen_lod,detail,distance,\
fps,frames,frame_ms,frame_max_ms,stream_ms,mesh_ms,render_ms,cull_ms,hiz_ms,\
clusters,drawn,culled,occluded_cells,in_view_cells,triangles,draws,quads,faces,holes,\
chunks,full,surface,pending,memory_mb,x,y,z,chunk_x,chunk_z,\
mesh_build_ms,upload_ms,verts_built,indices_built,verts_drawn,tris_built,lod_steps,\
gpu_shadow_ms,gpu_sky_ms,gpu_main_ms,gpu_hiz_ms,gpu_hud_ms,gpu_total_ms";

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stage(&self) -> &str {
        &self.stage
    }
}

impl Trends {
    pub const SECONDS: u64 = 120;

    pub fn record(&mut self, now: Instant, f: Frame, chunks: u32, memory_mb: f32) -> Option<Acc> {
        let a = &mut self.acc;
        a.frames += 1;
        a.frame_sum += f.frame_ms as f64;
        a.frame_max = a.frame_max.max(f.frame_ms);
        a.stream += f.stream_ms as f64;
        a.mesh += f.mesh_ms as f64;
        a.render += f.render_ms as f64;
        a.cull += f.cull_ms as f64;
        a.mesh_build += f.mesh_build_ms as f64;
        a.upload += f.upload_ms as f64;
        a.drawn_vertices += f.drawn_vertices as f64;
        a.triangles += f.triangles as f64;
        a.draws += f.draws as f64;
        a.drawn += f.drawn as f64;
        a.culled += f.culled as f64;
        a.occluded += f.occluded_cells as f64;
        a.in_view += f.in_view_cells as f64;
        a.hiz = f.hiz_ms;
        for (i, &ms) in f.gpu.iter().enumerate() {
            // 负值表示该帧没测到（pass 未运行或驱动不支持），计入平均值会失真。
            if ms >= 0.0 {
                a.gpu_sum[i] += ms as f64;
                a.gpu_count[i] += 1;
            }
        }
        if (now - self.last).as_secs() == 0 {
            return None;
        }
        self.last = now;
        let acc = std::mem::take(a);
        while self
            .points
            .front()
            .is_some_and(|p| (now - p.at).as_secs() >= Self::SECONDS)
        {
            self.points.pop_front();
        }
        self.points.push_back(TrendPoint {
            at: now,
            fps: acc.fps(),
            gpu_ms: acc.gpu_total(),
            chunks,
            memory_mb,
        });
        Some(acc)
    }
}

impl Metrics {
    /// 把累计的一秒写成一行；帧数为 0 时（例如最小化）不写空行。
    pub fn write_row(&mut self, a: Acc, row: Row) -> io::Result<()> {
        if a.frames == 0 {
            return Ok(());
        }
        let n = a.frames as f64;
        let frame_ms = (a.frame_sum / n) as f32;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let fields = [
            iso8601(now),
            format!("{:.1}", self.start.elapsed().as_secs_f32()),
            self.stage.clone(),
            row.mode.to_string(),
            u8::from(row.hiz).to_string(),
            u8::from(row.shadows).to_string(),
            u8::from(row.vsync).to_string(),
            u8::from(row.generation_lod).to_string(),
            row.detail.to_string(),
            row.distance.to_string(),
            format!("{:.1}", a.fps()),
            a.frames.to_string(),
            format!("{frame_ms:.2}"),
            format!("{:.2}", a.frame_max),
            format!("{:.2}", a.stream / n),
            format!("{:.2}", a.mesh / n),
            format!("{:.2}", a.render / n),
            format!("{:.2}", a.cull / n),
            format!("{:.2}", a.hiz),
            row.clusters.to_string(),
            format!("{:.1}", a.drawn / n),
            format!("{:.1}", a.culled / n),
            format!("{:.1}", a.occluded / n),
            format!("{:.1}", a.in_view / n),
            format!("{:.0}", a.triangles / n),
            format!("{:.1}", a.draws / n),
            row.quads.to_string(),
            row.faces.to_string(),
            row.holes.to_string(),
            row.loaded.to_string(),
            row.full.to_string(),
            row.surface.to_string(),
            row.pending.to_string(),
            format!("{:.1}", row.memory_mb),
            format!("{:.1}", row.pos[0]),
            format!("{:.1}", row.pos[1]),
            format!("{:.1}", row.pos[2]),
            row.chunk[0].to_string(),
            row.chunk[1].to_string(),
            format!("{:.2}", a.mesh_build / n),
            format!("{:.2}", a.upload / n),
            row.vertices.to_string(),
            row.indices.to_string(),
            format!("{:.0}", a.drawn_vertices / n),
            (row.quads * 2).to_string(),
            row.lod.clone(),
        ];
        let mut fields = fields.to_vec();
        for i in 0..SPANS {
            fields.push(
                a.gpu_ms(i)
                    .map_or_else(|| "-1".into(), |ms| format!("{ms:.2}")),
            );
        }
        fields.push(
            a.gpu_total()
                .map_or_else(|| "-1".into(), |ms| format!("{ms:.2}")),
        );
        debug_assert_eq!(fields.len(), Self::HEADER.split(',').count());
        writeln!(self.writer, "{}", fields.join(","))?;
        self.writer.flush()?;
        self.rows += 1;
        Ok(())
    }

    pub fn rows(&self) -> u64 {
        self.rows
    }
}

/// Unix 秒 → `YYYY-MM-DDTHH:MM:SSZ`（UTC，不依赖 chrono）。
pub fn iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant 的 civil_from_days：把「1970 起的日数」还原成日历日期。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_matches_known_utc_timestamps() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        // 2026-12-08T10:07:17Z
        assert_eq!(iso8601(1_796_724_437), "2026-12-08T10:07:17Z");
        assert_eq!(iso8601(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn one_second_aggregates_into_a_single_row() {
        let dir = std::env::temp_dir().join(format!(
            "minecraft-metrics-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut metrics = Metrics::create(&dir, "cpu", "gpu").unwrap();
        let frame = Frame {
            frame_ms: 20.0,
            render_ms: 4.0,
            cull_ms: 1.0,
            triangles: 1000,
            gpu: [0.5, 0.1, 3.0, 0.05, 0.2],
            ..Default::default()
        };
        let mut trends = Trends::default();
        let start = trends.last;
        assert!(trends.record(start, frame, 500, 128.5).is_none());
        assert!(trends.record(start, frame, 500, 128.5).is_none());
        let acc = trends
            .record(start + std::time::Duration::from_secs(1), frame, 500, 128.5)
            .unwrap();
        let point = trends.points.back().unwrap();
        assert_eq!(
            (point.fps, point.chunks, point.memory_mb),
            (50.0, 500, 128.5)
        );
        assert!((point.gpu_ms.unwrap() - 3.85).abs() < 0.0001);
        metrics
            .write_row(
                acc,
                Row {
                    quads: 10,
                    faces: 20,
                    holes: 0,
                    vertices: 40,
                    indices: 60,
                    lod: "1x3".into(),
                    clusters: 3,
                    mode: "TEXTURED",
                    hiz: true,
                    shadows: true,
                    vsync: false,
                    generation_lod: false,
                    detail: 16,
                    distance: 96,
                    loaded: 500,
                    full: 300,
                    surface: 200,
                    pending: 7,
                    memory_mb: 128.5,
                    pos: [1.0, 2.0, 3.0],
                    chunk: [0, 0],
                },
            )
            .unwrap();
        let csv = fs::read_to_string(metrics.path()).unwrap();
        let rows: Vec<_> = csv.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].split(',').count(), rows[1].split(',').count());
        let cols: Vec<_> = rows[1].split(',').collect();
        assert_eq!((cols[3], cols[4], cols[6]), ("TEXTURED", "1", "0"));
        // 3 帧 × 20 ms → FPS 50
        assert_eq!((cols[10], cols[11]), ("50.0", "3"));
        // 追加的 GPU 列：五个 pass + 合计
        assert_eq!(
            &cols[cols.len() - 6..],
            &["0.50", "0.10", "3.00", "0.05", "0.20", "3.85"]
        );
        metrics.writer.flush().unwrap();
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn history_expires_and_missing_gpu_is_not_a_zero_measurement() {
        let mut trends = Trends::default();
        let start = trends.last;
        for second in 1..=Trends::SECONDS + 1 {
            let f = Frame {
                gpu: [-1.0; SPANS],
                ..Default::default()
            };
            trends.record(start + std::time::Duration::from_secs(second), f, 2, 1.0);
        }
        assert_eq!(trends.points.len(), Trends::SECONDS as usize);
        assert!(trends.points.iter().all(|p| p.gpu_ms.is_none()));
        let late = start + std::time::Duration::from_secs(300);
        trends.record(
            late,
            Frame {
                gpu: [0.0; SPANS],
                ..Default::default()
            },
            0,
            0.0,
        );
        assert_eq!(trends.points.len(), 1);
        assert_eq!(trends.points[0].gpu_ms, Some(0.0));
    }
}
