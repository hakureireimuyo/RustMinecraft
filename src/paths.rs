//! 开发模式与发行模式（`feature = "dist"`）的运行期文件路径边界。
//!
//! - 开发模式（`cargo run` / `cargo test`）：所有运行期数据相对当前工作目录（`.`），便于工作区调试与测试隔离；
//!   运行日志写入 `./logs/`（已被 `.gitignore` 忽略）。
//! - 发行模式（打包产物）：便携优先。`settings.json`、`worlds/`、`backups/` 与运行日志默认直接位于可执行文件所在目录；
//!   若程序位于 macOS `.app` 包内部或所在目录只读（如 `Program Files`、只读 `.dmg`），自动回退到系统用户数据目录。

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

pub const IS_DIST: bool = cfg!(feature = "dist");
const APP_DIR_NAME: &str = "RustMinecraft";

struct ResolvedPaths {
    data_dir: PathBuf,
    log_dir: PathBuf,
}

static PATHS: OnceLock<ResolvedPaths> = OnceLock::new();

fn resolved() -> &'static ResolvedPaths {
    PATHS.get_or_init(|| resolve_for_runtime(IS_DIST))
}

fn resolve_for_runtime(is_dist: bool) -> ResolvedPaths {
    if !is_dist {
        return ResolvedPaths {
            data_dir: PathBuf::from("."),
            log_dir: PathBuf::from("logs"),
        };
    }

    let exe = std::env::current_exe().ok();
    let exe_dir = exe
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    let bundle_outer = exe_dir.as_deref().and_then(macos_app_outer_dir);
    let fallback = crate::config::os_user_data_dir()
        .map(|base| base.join(APP_DIR_NAME))
        .unwrap_or_else(|| PathBuf::from("."));

    // Inside a macOS `.app` bundle, keep worlds/settings outside the bundle so replacing `.app`
    // does not delete saves; place logs next to `.app` when writable, otherwise in `data_dir`.
    if let Some(outer) = bundle_outer {
        let data_dir = fallback;
        let log_dir = if dir_is_writable(&outer) {
            outer
        } else {
            data_dir.clone()
        };
        return ResolvedPaths { data_dir, log_dir };
    }

    if let Some(dir) = exe_dir
        && dir_is_writable(&dir)
    {
        return ResolvedPaths {
            data_dir: dir.clone(),
            log_dir: dir,
        };
    }

    ResolvedPaths {
        data_dir: fallback.clone(),
        log_dir: fallback,
    }
}

/// If `exe_dir` is `<outer>/<Name>.app/Contents/MacOS`, return `<outer>`.
fn macos_app_outer_dir(exe_dir: &Path) -> Option<PathBuf> {
    if exe_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = exe_dir.parent()?;
    if contents.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let app = contents.parent()?;
    let app_name = app.file_name()?.to_str()?;
    if !app_name.ends_with(".app") {
        return None;
    }
    app.parent().map(Path::to_path_buf)
}

fn dir_is_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(".mc_write_probe_{}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn data_dir() -> &'static Path {
    &resolved().data_dir
}

pub fn log_dir() -> &'static Path {
    &resolved().log_dir
}

pub fn settings_path() -> PathBuf {
    if !IS_DIST {
        return PathBuf::from(crate::config::SETTINGS_FILE);
    }
    data_dir().join(crate::config::SETTINGS_FILE)
}

pub fn worlds_dir() -> PathBuf {
    if !IS_DIST {
        return PathBuf::from(crate::world::spec::DIR);
    }
    data_dir().join(crate::world::spec::DIR)
}

pub fn backups_dir() -> PathBuf {
    if !IS_DIST {
        return PathBuf::from("backups");
    }
    data_dir().join("backups")
}

/// 发行版去掉终端窗口后，启动失败或未捕获 panic 写入 `crash.log`，避免双击静默消失无从排查。
pub fn record_fatal_error(kind: &str, detail: &str) {
    if !IS_DIST {
        return;
    }
    let dir = log_dir();
    let _ = fs::create_dir_all(dir);
    let path = dir.join("crash.log");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let stamp = crate::metrics::iso8601(now);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "[{stamp}] version={} os={} arch={} kind={kind}\n{detail}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_mode_uses_relative_working_directory_paths() {
        let dev = resolve_for_runtime(false);
        assert_eq!(dev.data_dir, Path::new("."));
        assert_eq!(dev.log_dir, Path::new("logs"));
    }

    #[test]
    fn detects_macos_app_bundle_outer_directory() {
        let bundle_exec = Path::new("/Users/player/Downloads/RustMinecraft.app/Contents/MacOS");
        assert_eq!(
            macos_app_outer_dir(bundle_exec).as_deref(),
            Some(Path::new("/Users/player/Downloads"))
        );
        assert_eq!(macos_app_outer_dir(Path::new("/usr/local/bin")), None);
    }

    #[test]
    fn writable_directory_probe_cleans_up_after_itself() {
        let dir = std::env::temp_dir().join(format!(
            "mc-path-probe-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        assert!(dir_is_writable(&dir));
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
