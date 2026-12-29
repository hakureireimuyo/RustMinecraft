//! A portable distribution owns its adjacent assets; Cargo runs from the project root.
pub mod pack;

use crate::{
    texture::{self, MaterialLibrary, v2},
    world::block,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub enum Selection<'a> {
    Strict,
    Runtime { explicit: Option<&'a Path> },
}

pub struct CompiledPacks {
    catalog: block::ModelCatalog,
    pub materials: MaterialLibrary,
    pub stats: v2::CompileStats,
    pub overrides: Vec<String>,
}

/// The same immutable inputs and slot ordering feed strict checks and the actual renderer.
fn compile_snapshot(
    set: &pack::PackSet,
    skipped: &[pack::SkippedPack],
) -> Result<CompiledPacks, pack::PackError> {
    let catalog = set.models()?;
    let names: Vec<_> = block::names().collect();
    let (materials, stats) = v2::compile_set(&names, set, skipped, catalog.materials())?;
    let overrides = set
        .block_models()
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    Ok(CompiledPacks {
        catalog,
        materials,
        stats,
        overrides,
    })
}

pub fn compile_packs(roots: &[PathBuf], selection: Selection<'_>) -> Result<CompiledPacks, String> {
    let strict = matches!(selection, Selection::Strict);
    let (mut set, mut skipped) = pack::PackSet::open(roots, strict)?;
    let explicit = match selection {
        Selection::Strict => {
            for member in set.members() {
                pack::check_member(member)?;
            }
            None
        }
        Selection::Runtime { explicit } => explicit,
    };
    if let Some(bad) = skipped.iter().find(|s| Some(s.root.as_path()) == explicit) {
        return Err(format!("显式指定的资源包无法使用: {}", bad.reason));
    }
    loop {
        match compile_snapshot(&set, &skipped) {
            Ok(compiled) => return Ok(compiled),
            Err(pack::PackError {
                member: Some(index),
                reason,
            }) if !strict && Some(set.members()[index].root.as_path()) != explicit => {
                // Removing one file's owner can reveal different models, bindings and PNGs.
                let root = set.remove(index).root;
                log::warn!("隔离资源包 {}: {reason}", root.display());
                skipped.push(pack::SkippedPack { root, reason });
            }
            Err(error) => return Err(error.reason),
        }
    }
}

pub fn prepare() -> Result<MaterialLibrary, String> {
    let started = std::time::Instant::now();
    let extra = crate::config::resource_pack();
    let roots = texture::discover_packs(&root(), extra.as_deref())
        .map_err(|e| format!("无法枚举资源包: {e}"))?;
    let library = prepare_roots(roots, extra.as_deref())?;
    log::info!("素材加载耗时 {:?}", started.elapsed());
    Ok(library)
}

pub(crate) fn prepare_roots(
    roots: Vec<PathBuf>,
    explicit: Option<&Path>,
) -> Result<MaterialLibrary, String> {
    let (catalog, materials) = if texture::has_v2_pack(&roots) {
        let compiled = compile_packs(&roots, Selection::Runtime { explicit })?;
        let report = compiled.materials.report();
        log::info!(
            "v2 模型覆盖 [{}]，绑定面 {}/{}，回退 {}，失败 {}，{} 层 × {}px，读取 {} 张外部贴图 / {} B",
            compiled.overrides.join(", "),
            report.bound_faces,
            report.total_faces,
            report.fallback_faces,
            report.failed_decodes,
            report.layers,
            report.tile_size,
            compiled.stats.files_read,
            compiled.stats.bytes_read
        );
        (compiled.catalog, compiled.materials)
    } else {
        let catalog = block::ModelCatalog::prepare(&[])?;
        let names: Vec<_> = block::names().collect();
        let materials = MaterialLibrary::load_legacy(&names, roots, explicit, catalog.materials())?;
        (catalog, materials)
    };
    // Sole publication point: no fallible resource work remains after this call.
    catalog.install()?;
    Ok(materials)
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
