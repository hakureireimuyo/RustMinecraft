//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
use std::path::PathBuf;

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
