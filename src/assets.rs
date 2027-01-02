//! A portable distribution owns its adjacent assets; standalone builds carry embedded snapshots.
pub mod pack;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));
}

#[used]
static EMBEDDED_APP_LICENSE: &str = include_str!("../LICENSE");

#[used]
static EMBEDDED_FONT_LICENSE: &str =
    include_str!("../assets/fonts/DejaVuSansMono-LICENSE.txt");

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

pub const fn has_embedded_assets() -> bool {
    embedded::EMBEDDED_ASSETS_BUNDLED
}

pub fn embedded_pack_count() -> usize {
    embedded::EMBEDDED_PACKS.len()
}

pub fn embedded_scenes() -> &'static [(&'static str, &'static [u8])] {
    embedded::EMBEDDED_SCENES
}

pub fn embedded_scene(name: &str) -> Option<&'static [u8]> {
    embedded::EMBEDDED_SCENES
        .iter()
        .find_map(|&(stem, bytes)| (stem == name).then_some(bytes))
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
    let inputs: Vec<_> = roots
        .iter()
        .map(|p| pack::PackInput::Disk(p.as_path()))
        .collect();
    compile_inputs(&inputs, selection)
}

pub fn compile_inputs(
    inputs: &[pack::PackInput<'_>],
    selection: Selection<'_>,
) -> Result<CompiledPacks, String> {
    let strict = matches!(selection, Selection::Strict);
    let (mut set, mut skipped) = pack::PackSet::open_inputs(inputs, strict)?;
    let explicit = match selection {
        Selection::Strict => {
            set.check_originals()?;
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

pub fn compile_embedded_strict() -> Result<CompiledPacks, String> {
    if !has_embedded_assets() {
        return Err("当前可执行文件未内嵌发行资产（仅单文件发行版包含内嵌资源包）".into());
    }
    let labels: Vec<PathBuf> = embedded::EMBEDDED_PACKS
        .iter()
        .map(|(name, _)| PathBuf::from(format!("embedded://assets/pbr/{name}")))
        .collect();
    let inputs: Vec<_> = labels
        .iter()
        .zip(embedded::EMBEDDED_PACKS)
        .map(|(label, &(_, bytes))| pack::PackInput::Embedded { label, bytes })
        .collect();
    compile_inputs(&inputs, Selection::Strict)
}

pub fn prepare() -> Result<MaterialLibrary, String> {
    let started = std::time::Instant::now();
    let extra = crate::config::resource_pack();
    let disk_roots = discover_runtime_disk_packs(extra.as_deref())
        .map_err(|e| format!("无法枚举资源包: {e}"))?;
    let library = prepare_with_embedded(disk_roots, extra.as_deref())?;
    log::info!("素材加载耗时 {:?}", started.elapsed());
    Ok(library)
}

fn discover_runtime_disk_packs(extra: Option<&Path>) -> std::io::Result<Vec<PathBuf>> {
    if has_embedded_assets() {
        // Standalone single-file builds must not accidentally pick up random working-directory
        // assets; only an explicit adjacent `assets/` directory or `MC_RESOURCE_PACK` overlays.
        match adjacent_root() {
            Some(dir) => texture::discover_packs(&dir, extra),
            None => Ok(extra.map(Path::to_path_buf).into_iter().collect()),
        }
    } else {
        texture::discover_packs(&root(), extra)
    }
}

pub(crate) fn prepare_roots(
    roots: Vec<PathBuf>,
    explicit: Option<&Path>,
) -> Result<MaterialLibrary, String> {
    let inputs: Vec<_> = roots
        .iter()
        .map(|p| pack::PackInput::Disk(p.as_path()))
        .collect();
    prepare_inputs(&inputs, explicit)
}

fn prepare_with_embedded(
    disk_roots: Vec<PathBuf>,
    explicit: Option<&Path>,
) -> Result<MaterialLibrary, String> {
    let labels: Vec<PathBuf> = embedded::EMBEDDED_PACKS
        .iter()
        .map(|(name, _)| PathBuf::from(format!("embedded://assets/pbr/{name}")))
        .collect();
    let mut inputs: Vec<pack::PackInput<'_>> = labels
        .iter()
        .zip(embedded::EMBEDDED_PACKS)
        .map(|(label, &(_, bytes))| pack::PackInput::Embedded { label, bytes })
        .collect();
    inputs.extend(disk_roots.iter().map(|p| pack::PackInput::Disk(p.as_path())));
    prepare_inputs(&inputs, explicit)
}

fn prepare_inputs(
    inputs: &[pack::PackInput<'_>],
    explicit: Option<&Path>,
) -> Result<MaterialLibrary, String> {
    let compiled = compile_inputs(inputs, Selection::Runtime { explicit })?;
    let report = compiled.materials.report();
    for pack in report.loaded_packs() {
        log::info!("已加载 v2 资源包: {}", pack.root.display());
    }
    log::info!(
        "v2 模型覆盖 [{}]，绑定面 {}/{}，回退 {}，隔离 {} 个包，{} 层 × {}px，读取 {} 张外部贴图 / {} B，编译 {} 套材质，含 mip 纹理 {} B",
        compiled.overrides.join(", "),
        report.bound_faces,
        report.total_faces,
        report.fallback_faces,
        report.skipped_packs(),
        report.layers,
        report.tile_size,
        compiled.stats.files_read,
        compiled.stats.bytes_read,
        compiled.stats.materials_decoded,
        compiled.materials.gpu_bytes_estimate()
    );
    // Sole publication point: no fallible resource work remains after this call.
    compiled.catalog.install()?;
    Ok(compiled.materials)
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

pub fn adjacent_root() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("assets")))
        .filter(|p| p.is_dir())
}

pub fn runtime_scenes_dir() -> Option<PathBuf> {
    let base = if has_embedded_assets() {
        adjacent_root()?
    } else {
        root()
    };
    let dir = base.join("scenes");
    dir.is_dir().then_some(dir)
}

pub fn root() -> PathBuf {
    adjacent_root().unwrap_or_else(|| PathBuf::from("assets"))
}

#[test]
fn repository_resolves_single_assets_root_without_requiring_local_sqlite_packs() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    assert!(base.join("scenes").is_dir());
    assert!(!EMBEDDED_FONT_LICENSE.is_empty());
    assert_eq!(
        crate::texture::roster::default_path(),
        root().join("pbr").join("materials.sqlite")
    );
}

#[test]
fn model_files_are_named_after_their_block() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/content/models");
    assert_eq!(
        validate_model_file(&dir.join("torch.glb")).unwrap(),
        "torch"
    );
    assert!(validate_model_file(&dir.join("missing.glb")).is_err());
    assert!(validate_model_file(Path::new("torch.mcmodel")).is_err());
}
