//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
pub mod pack;

use crate::world::block;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

/// Install the bundled standard glTF models before any worker caches a block lookup.
pub fn install_models() -> Result<(), String> {
    block::install_models(&[]).map_err(|e| format!("内置 glTF 模型无效: {e}"))
}

/// Validate one standard `.glb`. The file stem names the block, e.g. `torch.glb`.
pub fn validate_model_file(path: &Path) -> Result<String, String> {
    let block = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|_| path.extension().and_then(|e| e.to_str()) == Some("glb"))
        .ok_or_else(|| {
            format!(
                "{}: 需要以方块 ID 命名的 .glb 文件，例如 torch.glb",
                path.display()
            )
        })?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take((block::MAX_MODEL_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
    block::validate_glb_for_block(block, &bytes).map_err(|e| {
        format!(
            "{}: {e}，请在 Blender 中检查后重新导出 glTF 二进制",
            path.display()
        )
    })?;
    Ok(block.to_owned())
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

#[test]
fn model_files_are_named_after_their_block() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/mc-content/models");
    assert_eq!(
        validate_model_file(&dir.join("torch.glb")).unwrap(),
        "torch"
    );
    assert!(validate_model_file(&dir.join("missing.glb")).is_err());
    assert!(validate_model_file(Path::new("torch.mcmodel")).is_err());
}
