//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
use std::path::PathBuf;

pub fn root() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("assets")))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("assets"));
    let has_content = |dir: &PathBuf| dir.join("pbr").is_dir() || dir.join("scenes").is_dir();
    if has_content(&base) {
        return base;
    }
    // 仓库当前把资源放在 assets/assets 下；干净检出时自动落到这一层。
    let nested = base.join("assets");
    if has_content(&nested) {
        return nested;
    }
    base
}
