//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
use std::path::{Path, PathBuf};

pub fn root_for(category: &str) -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("assets")))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("assets"));
    resolve_category(&base, category)
}

fn resolve_category(base: &Path, category: &str) -> PathBuf {
    // 开发目录中场景和材质可能位于不同层级，发布包优先使用直接子目录。
    let nested = base.join("assets");
    if !base.join(category).is_dir() && nested.join(category).is_dir() {
        nested
    } else {
        base.to_owned()
    }
}

#[test]
fn repository_resolves_scenes_and_materials_independently() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    assert_eq!(resolve_category(&base, "scenes"), base);
    let materials = resolve_category(&base, "pbr").join("pbr/exports");
    assert!(materials.join("blocks.json").is_file());
    assert!(materials.join("manifest.json").is_file());
}
