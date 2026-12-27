//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
use crate::world::block;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub fn model_path() -> PathBuf {
    root().join("models/blocks.mcmodel")
}

pub fn load_models(path: &Path, install: bool) -> Result<(), String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take((block::MAX_MODEL_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("无法读取 {}: {e}，请恢复完整的模型库", path.display()))?;
    let result = if install {
        block::install_models(&bytes)
    } else {
        block::validate_models(&bytes)
    };
    result.map_err(|e| format!("{}: {e}，请在 Blender 中检查并重新发布", path.display()))
}

pub fn root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("assets")))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("assets"))
}

#[test]
fn repository_resolves_single_assets_root_without_requiring_local_sqlite_packs() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    assert!(base.join("scenes").is_dir());
    assert_eq!(
        crate::texture::roster::default_path(),
        root().join("pbr").join("materials.sqlite")
    );
}
