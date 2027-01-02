//! Optional process-wide diagnostics.
//!
//! - 开发模式下控制台保持 `RUST_LOG`（默认 `info`），运行日志写到 `./logs/`；
//! - 发行模式（`feature = "dist"`）下无终端控制台输出，运行日志默认关闭，玩家可在设置中随时开启或关闭，
//!   日志文件生成在可执行文件相同位置（只读目录时自动回退到用户数据目录）。

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static CLI_FORCED: AtomicBool = AtomicBool::new(false);
static LOGGER: OnceLock<&'static Logger> = OnceLock::new();

pub fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

struct Logger {
    console: env_logger::Logger,
    console_filter: LevelFilter,
    sink: Mutex<Option<Sink>>,
    control: Mutex<Option<Guard>>,
}

struct Sink {
    start: Instant,
    tx: SyncSender<Option<String>>,
    dropped: Arc<AtomicU64>,
}

pub struct Guard {
    pub path: PathBuf,
    tx: SyncSender<Option<String>>,
    thread: Option<JoinHandle<()>>,
}

impl Guard {
    fn drain_and_close(mut self) {
        let _ = self.tx.send(None);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.tx.send(None);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

pub struct SessionGuard {
    pub path: PathBuf,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        shutdown();
    }
}

fn open(dir: &Path) -> io::Result<(Sink, Guard)> {
    fs::create_dir_all(dir)?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let stamp = crate::metrics::iso8601(now.as_secs());
    let path = dir.join(format!(
        "runtime-{}-{}-{}.log",
        stamp.replace(':', ""),
        now.subsec_millis(),
        std::process::id()
    ));
    let mut file = File::create_new(&path)?;
    let start = Instant::now();
    writeln!(
        file,
        "start={stamp} version={} mode={} os={} arch={} debug_assertions={} threads={} timing=count/total_ms/max_ms",
        env!("CARGO_PKG_VERSION"),
        if crate::paths::IS_DIST { "dist" } else { "dev" },
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(debug_assertions),
        thread::available_parallelism().map_or(0, |n| n.get())
    )?;
    let (tx, rx) = mpsc::sync_channel::<Option<String>>(512);
    let dropped = Arc::new(AtomicU64::new(0));
    let sink = Sink {
        start,
        tx: tx.clone(),
        dropped: dropped.clone(),
    };
    let worker = thread::Builder::new()
        .name("runtime-log".into())
        .spawn(move || {
            let mut write = || -> io::Result<()> {
                while let Ok(Some(line)) = rx.recv() {
                    file.write_all(line.as_bytes())?;
                }
                writeln!(
                    file,
                    "+{}ms end dropped={}",
                    start.elapsed().as_millis(),
                    dropped.load(Relaxed)
                )?;
                file.flush()
            };
            if let Err(e) = write()
                && !crate::paths::IS_DIST
            {
                eprintln!("运行日志写入失败: {e}");
            }
        })?;
    Ok((
        sink,
        Guard {
            path,
            tx,
            thread: Some(worker),
        },
    ))
}

impl Logger {
    fn should_capture(meta: &Metadata<'_>) -> bool {
        meta.level() <= Level::Warn
            || (meta.level() == Level::Info
                && (meta.target() == "runtime"
                    || (meta.target().starts_with("minecraft")
                        && meta.target() != "minecraft::app::console")))
    }

    fn set_active(&self, active: bool, dir: &Path) -> Option<PathBuf> {
        let mut control = self.control.lock().unwrap_or_else(|e| e.into_inner());
        if active {
            if let Some(existing) = control.as_ref() {
                return Some(existing.path.clone());
            }
            match open(dir) {
                Ok((sink, guard)) => {
                    let path = guard.path.clone();
                    if !crate::paths::IS_DIST {
                        eprintln!("运行日志写入 {}", path.display());
                    }
                    *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
                    ENABLED.store(true, Relaxed);
                    log::set_max_level(self.console_filter.max(LevelFilter::Info));
                    *control = Some(guard);
                    drop(control);
                    log::info!(target: "runtime", "log_opened path={}", path.display());
                    Some(path)
                }
                Err(e) => {
                    if !crate::paths::IS_DIST {
                        eprintln!("无法创建运行日志: {e}");
                    }
                    None
                }
            }
        } else {
            if control.is_some() {
                // Emit final stage counters while sink is still installed and unlocked (no re-entrant lock).
                report();
                ENABLED.store(false, Relaxed);
                *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
                log::set_max_level(self.console_filter);
                if let Some(guard) = control.take() {
                    drop(control);
                    guard.drain_and_close();
                }
            }
            None
        }
    }
}

impl Log for Logger {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        (ENABLED.load(Relaxed) && Self::should_capture(meta))
            || (meta.target() != "runtime" && self.console.enabled(meta))
    }

    fn log(&self, record: &Record<'_>) {
        if ENABLED.load(Relaxed)
            && Self::should_capture(record.metadata())
            && let Some(sink) = self.sink.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        {
            let line = format!(
                "+{}ms {} [{}] {} {}\n",
                sink.start.elapsed().as_millis(),
                record.level(),
                thread::current().name().unwrap_or("worker"),
                record.target(),
                record.args()
            );
            if let Err(TrySendError::Full(_)) = sink.tx.try_send(Some(line)) {
                sink.dropped.fetch_add(1, Relaxed);
            }
        }
        if !crate::paths::IS_DIST && record.target() != "runtime" {
            self.console.log(record);
        }
    }

    fn flush(&self) {
        if !crate::paths::IS_DIST {
            self.console.flush();
        }
    }
}

pub fn init(cli_requested: bool) -> Option<SessionGuard> {
    let console = if crate::paths::IS_DIST {
        env_logger::Builder::new()
            .filter_level(LevelFilter::Off)
            .build()
    } else {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).build()
    };
    let console_filter = console.filter();
    let leaked: &'static Logger = *LOGGER.get_or_init(|| {
        let instance: &'static Logger = Box::leak(Box::new(Logger {
            console,
            console_filter,
            sink: Mutex::new(None),
            control: Mutex::new(None),
        }));
        let _ = log::set_logger(instance);
        log::set_max_level(console_filter);

        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if enabled() {
                log::error!(target: "runtime", "panic {info}");
            }
            crate::paths::record_fatal_error("panic", &info.to_string());
            previous(info);
        }));
        instance
    });

    CLI_FORCED.store(cli_requested, Relaxed);
    if cli_requested {
        leaked
            .set_active(true, crate::paths::log_dir())
            .map(|path| SessionGuard { path })
    } else {
        None
    }
}

/// 根据用户在 `SETTINGS` 中的开关实时启停运行日志（命令行显式传了 `--runtime-log` 时本次会话保持开启）。
pub fn set_user_enabled(user_enabled: bool) {
    let Some(logger) = LOGGER.get().copied() else {
        return;
    };
    let target = CLI_FORCED.load(Relaxed) || user_enabled;
    let _ = logger.set_active(target, crate::paths::log_dir());
}

pub fn shutdown() {
    CLI_FORCED.store(false, Relaxed);
    if let Some(logger) = LOGGER.get().copied() {
        let _ = logger.set_active(false, crate::paths::log_dir());
    }
}

#[derive(Default)]
struct Sample {
    count: u64,
    total: Duration,
    peak: Duration,
}
pub struct Stage(Mutex<Sample>);
pub struct Timer(&'static Stage, Instant);
impl Drop for Timer {
    fn drop(&mut self) {
        self.0.record(self.1.elapsed());
    }
}
impl Stage {
    pub fn start(&'static self) -> Option<Timer> {
        enabled().then(|| Timer(self, Instant::now()))
    }
    pub fn record(&self, elapsed: Duration) {
        if !enabled() {
            return;
        }
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.count += 1;
        s.total += elapsed;
        s.peak = s.peak.max(elapsed);
    }
    pub fn hit(&self) {
        self.record(Duration::ZERO);
    }
}

// Worker times overlap each other and the main thread. Only completed calls are counted.
macro_rules! stages {
    ($($name:ident),*) => {
        $(pub static $name: Stage = Stage(Mutex::new(Sample {
            count: 0, total: Duration::ZERO, peak: Duration::ZERO,
        }));)*
        const STAGES: &[(&str, &Stage)] = &[$((stringify!($name), &$name)),*];
    }
}

pub fn report() {
    let mut line = String::new();
    for (name, stage) in STAGES {
        let s = std::mem::take(&mut *stage.0.lock().unwrap_or_else(|e| e.into_inner()));
        if s.count > 0 {
            let _ = write!(
                line,
                " {name}={}/{:.3}/{:.3}",
                s.count,
                s.total.as_secs_f64() * 1000.,
                s.peak.as_secs_f64() * 1000.
            );
        }
    }
    if !line.is_empty() {
        log::info!(target: "runtime", "work{line}");
    }
}

stages!(
    FRAME,
    STREAM,
    DEMAND,
    VEGETATION,
    PLAN,
    VEG_UPLOAD,
    UI,
    WEATHER,
    MESH,
    TILES,
    RENDER,
    ACQUIRE,
    SUBMIT,
    PRESENT,
    TIMEOUT,
    OCCLUDED,
    OUTDATED,
    DB_WAIT,
    DB_ACCESS,
    WRITE_WAIT,
    COMMIT,
    EDIT,
    SAVE,
    FULL_GEN,
    SURFACE_GEN,
    LEAF_HIT,
    LEAF_MISS,
    PARENT_HIT,
    PARENT_MISS,
    TILE_HIT,
    TILE_GEN,
    TILE_MIXED
);

pub fn snapshot(
    world: &crate::world::World,
    renderer: &crate::render::Renderer,
    camera: &crate::camera::Camera,
) {
    let tiles = world.tile_scheduler();
    let veg = world.vegetation();
    let s = renderer.stats;
    log::info!(target: "runtime", "stream pos={:.2?} yaw_deg={:.1} pitch_deg={:.1} full={} surfaces={} bytes={} {:?}",
        camera.position.to_array(), camera.yaw.to_degrees(), camera.pitch.to_degrees(), world.full_count(), world.surface_count(), world.memory_bytes(), world.stream_stats());
    log::info!(target: "runtime", "tiles pending={} active={} resident={} published={} reserved_bytes={} stale={} deferred={} drawn={}",
        tiles.pending_count(), tiles.active_count(), tiles.published_len(), tiles.published_count(), tiles.reserved_bytes(), tiles.dropped_stale(), tiles.deferred_backpressure(), s.far_tiles);
    log::info!(target: "runtime", "vegetation pending={} active={} reserved_bytes={} stale={} deferred={} summaries={} batches={} instances={} draws={} upload_bytes={}",
        veg.pending_count(), veg.active_count(), veg.reserved_bytes(), veg.dropped_stale(), veg.deferred_backpressure(), veg.summary_publish_count(), veg.instance_publish_count(), s.vegetation_instances, s.vegetation_draws, s.vegetation_upload_bytes);
    log::info!(target: "runtime", "renderer draws={} binds={} triangles={} gpu_ms={:.2?} {:?} {:?}",
        s.draws, s.binds, s.triangles, s.gpu_ms, renderer.geometry_totals(), renderer.memory_usage());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_file_toggles_live_keeps_events_with_console_off_and_drains_on_close() {
        let dir = std::env::temp_dir().join(format!("mc-log-{:016x}", getrandom::u64().unwrap()));
        let logger = Logger {
            console: env_logger::Builder::new()
                .filter_level(LevelFilter::Off)
                .build(),
            console_filter: LevelFilter::Off,
            sink: Mutex::new(None),
            control: Mutex::new(None),
        };
        // Default OFF: no directory or log file created.
        assert!(!dir.exists());

        logger.set_active(true, &dir);
        assert!(ENABLED.load(Relaxed));
        for (level, target, message) in [
            (Level::Info, "runtime", "session opened"),
            (Level::Info, "minecraft::app", "spawn ready"),
            (Level::Info, "minecraft::app::console", "private input"),
            (Level::Info, "wgpu", "skip noise"),
            (Level::Warn, "wgpu", "surface warning"),
        ] {
            logger.log(
                &Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("{message}"))
                    .build(),
            );
        }

        logger.set_active(false, &dir);
        assert!(!ENABLED.load(Relaxed));

        // Events after turning OFF must not write to closed file or reopen one.
        logger.log(
            &Record::builder()
                .level(Level::Info)
                .target("runtime")
                .args(format_args!("after off"))
                .build(),
        );

        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        let text = fs::read_to_string(&files[0]).unwrap();
        assert!(text.contains("session opened") && text.contains("spawn ready"));
        assert!(text.contains("surface warning"));
        assert!(!text.contains("private input") && !text.contains("skip noise"));
        assert!(!text.contains("after off"));
        assert!(text.ends_with("end dropped=0\n"));
        fs::remove_dir_all(dir).unwrap();
    }
}
