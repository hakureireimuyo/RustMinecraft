//! 资产公共协议阶段二（2B）：v2 SQLAR 标准 PNG 材质解码、多包路径合并与运行时编译。
//!
//! 规则（见 `docs/game/asset-protocol.md`）：
//! 1. 先按资源包优先级合并逻辑路径索引，再解析材质套装；被上层覆盖的原件不读取 BLOB、不解码；
//! 2. 文件覆盖与面绑定独立合并：`faces` 模式下显式空材质名清除下层绑定并回到内置回退，绝不回查下层包；
//! 3. 具名材质套装以 `textures/<材质>/basecolor.png` 为入口，同套内继承与覆盖的 PNG 尺寸必须一致；
//! 4. 按用途解码六类标准 PNG：
//!    - `basecolor.png`：sRGB 基础色 + 线性不透明度（不预乘 Alpha；普通不透明方块拒绝绑定含透明像素的材质）；
//!    - `normal.png`：线性 RGB 切线空间法线（+X 右、+Y 上、+Z 外），仅在此处翻转一次 Y→V；
//!    - `orm.png`：线性 RGB（`R = AO`、`G = Roughness` 换算光滑度、`B = Metallic`）；
//!    - `emissive.png`：sRGB 彩色自发光（进入独立 `Rgba8UnormSrgb` 纹理数组，不转灰）；
//!    - `height.png`：线性灰度（128 为零平面）；
//!    - `f0.png`：线性灰度（独立电介质反射率，缺省 10 ≈ 0.04）。

use super::{
    FaceBinding, MaterialLibrary, MaterialReport, PackReport, PackStatus,
    source::{
        BlockBindingRecord, FACE_NAMES, FaceAction, Tile, fallback_color,
        roughness_byte_to_smoothness,
    },
};
use crate::{assets::pack, world::block};
use image::{ColorType, ImageDecoder, Rgba, RgbaImage, imageops};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
};

const SLOTS: [&str; 6] = [
    "basecolor.png",
    "normal.png",
    "orm.png",
    "emissive.png",
    "height.png",
    "f0.png",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompileStats {
    pub files_read: usize,
    pub bytes_read: usize,
    pub materials_decoded: usize,
}

struct OpenPack {
    root: PathBuf,
    conn: Connection,
    blocks: Vec<BlockBindingRecord>,
}

#[derive(Clone, Copy)]
struct FileSource {
    pack_index: usize,
}

#[derive(Clone)]
struct BoundFace {
    material: String,
    pack_index: usize,
}

/// 探测给定路径列表中是否存在 `format_version = 2` 的资源包。
pub(super) fn has_v2_pack(roots: &[PathBuf]) -> bool {
    roots.iter().any(|path| {
        if !path.is_file() {
            return false;
        }
        let Ok(conn) = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            return false;
        };
        let version: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'format_version'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        version.as_deref() == Some(pack::FORMAT_VERSION)
    })
}

/// 严格校验并编译一组按覆盖顺序排列的 v2 资源包（供 CLI `pack check` 与发行检查使用）。
pub fn compile_strict(
    blocks: &[&str],
    roots: &[PathBuf],
    custom: &[String],
) -> Result<(MaterialLibrary, CompileStats), String> {
    let mut open_packs = Vec::with_capacity(roots.len());
    let mut reports = Vec::with_capacity(roots.len());
    let mut merged_files: HashMap<String, FileSource> = HashMap::new();

    for (pack_index, root) in roots.iter().enumerate() {
        let (opened, entries) = open_v2_pack(root)?;
        for entry in entries {
            merged_files.insert(entry.name, FileSource { pack_index });
        }
        reports.push(PackReport {
            root: root.clone(),
            status: PackStatus::Loaded,
            bound_faces: 0,
        });
        open_packs.push(opened);
    }

    let face_bindings = merge_face_bindings(blocks, &open_packs, &mut reports)?;
    let (library, stats) = build_library(
        blocks,
        custom,
        &open_packs,
        &merged_files,
        &face_bindings,
        reports,
        true,
    )?;
    let limit = wgpu::Limits::default().max_texture_array_layers as usize;
    if library.colors.len() > limit {
        return Err(format!(
            "资源包组合需要 {} 个纹理层，超过渲染上限 {limit}",
            library.colors.len()
        ));
    }
    Ok((library, stats))
}

/// 容错编译一组资源包（自动发现坏包或非 v2 包时隔离跳过，单个损坏材质回退而不中断启动）。
pub(super) fn compile_resilient(
    blocks: &[&'static str],
    roots: Vec<PathBuf>,
    custom: &[String],
) -> MaterialLibrary {
    let mut open_packs = Vec::new();
    let mut reports = Vec::with_capacity(roots.len());
    let mut pack_to_report = Vec::new();
    let mut merged_files: HashMap<String, FileSource> = HashMap::new();

    for root in roots {
        match open_v2_pack(&root) {
            Ok((opened, entries)) => {
                let pack_index = open_packs.len();
                for entry in entries {
                    merged_files.insert(entry.name, FileSource { pack_index });
                }
                pack_to_report.push(reports.len());
                reports.push(PackReport {
                    root,
                    status: PackStatus::Loaded,
                    bound_faces: 0,
                });
                open_packs.push(opened);
            }
            Err(err) => {
                log::warn!("Skipping v2 resource pack {}: {err}", root.display());
                reports.push(PackReport {
                    root,
                    status: PackStatus::Skipped(err),
                    bound_faces: 0,
                });
            }
        }
    }

    let mut active_reports: Vec<PackReport> = pack_to_report
        .iter()
        .map(|&idx| reports[idx].clone())
        .collect();
    let face_bindings = match merge_face_bindings(blocks, &open_packs, &mut active_reports) {
        Ok(bindings) => bindings,
        Err(err) => {
            log::warn!("面绑定合并异常，回退默认材质: {err}");
            vec![None; blocks.len() * 6]
        }
    };
    for (pack_idx, &report_idx) in pack_to_report.iter().enumerate() {
        reports[report_idx].bound_faces = active_reports[pack_idx].bound_faces;
    }

    let (library, _) = build_library(
        blocks,
        custom,
        &open_packs,
        &merged_files,
        &face_bindings,
        reports,
        false,
    )
    .expect("resilient material compilation never fails fatally");
    library
}

fn open_v2_pack(root: &Path) -> Result<(OpenPack, Vec<pack::ArchiveEntry>), String> {
    let conn = pack::open_readonly(root)?;
    let entries = pack::list_entries_on(&conn, root)?;
    let blocks = read_block_bindings(&conn, root)?;
    Ok((
        OpenPack {
            root: root.to_path_buf(),
            conn,
            blocks,
        },
        entries,
    ))
}

fn read_block_bindings(conn: &Connection, root: &Path) -> Result<Vec<BlockBindingRecord>, String> {
    let has_roster: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'block_roster')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("{}: 检查 block_roster 失败: {e}", root.display()))?;
    if !has_roster {
        return Ok(Vec::new());
    }

    let mut faces_by_block: HashMap<String, HashMap<String, String>> = HashMap::new();
    let has_faces: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'block_faces')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("{}: 检查 block_faces 失败: {e}", root.display()))?;
    if has_faces {
        let mut stmt = conn
            .prepare("SELECT block_id, face, material FROM block_faces")
            .map_err(|e| format!("{}: 读取 block_faces 失败: {e}", root.display()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("{}: 遍历 block_faces 失败: {e}", root.display()))?;
        for row in rows {
            let (block_id, face, material) = row.map_err(|e| format!("{}: {e}", root.display()))?;
            if !FACE_NAMES.contains(&face.as_str()) {
                return Err(format!(
                    "{}: block_faces 含有未知面 `{face}`（方块 `{block_id}`）",
                    root.display()
                ));
            }
            faces_by_block
                .entry(block_id)
                .or_default()
                .insert(face, material);
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT block_id, mode, all_material FROM block_roster ORDER BY sort_order, block_id",
        )
        .map_err(|e| format!("{}: 读取 block_roster 失败: {e}", root.display()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| format!("{}: 遍历 block_roster 失败: {e}", root.display()))?;
    let mut blocks = Vec::new();
    for row in rows {
        let (id, mode, all_material) = row.map_err(|e| format!("{}: {e}", root.display()))?;
        if mode != "all" && mode != "faces" {
            return Err(format!(
                "{}: 方块 `{id}` 的绑定模式 `{mode}` 无效",
                root.display()
            ));
        }
        let faces = faces_by_block.remove(&id).unwrap_or_default();
        blocks.push(BlockBindingRecord {
            id,
            mode,
            all_material,
            faces,
        });
    }
    Ok(blocks)
}

fn merge_face_bindings(
    blocks: &[&str],
    packs: &[OpenPack],
    reports: &mut [PackReport],
) -> Result<Vec<Option<BoundFace>>, String> {
    let mut merged: Vec<Option<BoundFace>> = vec![None; blocks.len() * 6];
    for (pack_index, pack) in packs.iter().enumerate() {
        let mut pack_touched = 0usize;
        for record in &pack.blocks {
            let resolved = record.resolved_faces();
            if resolved.iter().all(|a| matches!(a, FaceAction::Unchanged)) {
                continue;
            }
            let Some(block_idx) = blocks.iter().position(|name| *name == record.id) else {
                continue;
            };
            for (face, action) in resolved.into_iter().enumerate() {
                let slot = &mut merged[block_idx * 6 + face];
                match action {
                    FaceAction::Unchanged => {}
                    FaceAction::Clear => {
                        // 显式清空直接切断下层继承，后续不再回查下层包。
                        *slot = None;
                    }
                    FaceAction::Bind(material) => {
                        *slot = Some(BoundFace {
                            material: material.to_owned(),
                            pack_index,
                        });
                        pack_touched += 1;
                    }
                }
            }
        }
        // 统计本包在合并路径中提供的模型具名材质覆盖。
        if let Some(report) = reports.get_mut(pack_index) {
            report.bound_faces = pack_touched;
        }
    }
    Ok(merged)
}

fn build_library(
    blocks: &[&str],
    custom: &[String],
    packs: &[OpenPack],
    merged_files: &HashMap<String, FileSource>,
    face_bindings: &[Option<BoundFace>],
    mut reports: Vec<PackReport>,
    strict: bool,
) -> Result<(MaterialLibrary, CompileStats), String> {
    let mut stats = CompileStats::default();
    let mut tiles = vec![Tile::missing()];
    let mut defaults: HashMap<block::BlockId, usize> = HashMap::new();
    let mut decoded_cache: HashMap<String, Result<usize, String>> = HashMap::new();

    let mut faces = Vec::with_capacity(blocks.len() * 6 + custom.len());
    let mut missing_bindings = 0usize;
    let mut failed_decodes = 0usize;
    let mut bound_faces = 0usize;
    let mut height_faces = 0usize;
    let mut normal_ao_faces = 0usize;

    let mut resolve_material =
        |material: &str, requester: &str, tiles: &mut Vec<Tile>| -> Result<usize, String> {
            if let Some(cached) = decoded_cache.get(material) {
                return cached.clone();
            }
            let result =
                decode_material_set(material, packs, merged_files, &mut stats).map(|tile| {
                    tiles.push(tile);
                    tiles.len() - 1
                });
            decoded_cache.insert(material.to_owned(), result.clone());
            result.map_err(|e| format!("{requester}: {e}"))
        };

    // 1. 解析普通方块六面绑定。
    for (slot, bound) in face_bindings.iter().enumerate() {
        let block_name = blocks[slot / 6];
        let face_name = FACE_NAMES[slot % 6];
        let block_id = block::id_named(block_name);
        let allows_opacity = block_id.is_some_and(block::accepts_opacity);

        let layer = match bound {
            Some(BoundFace {
                material,
                pack_index,
            }) => {
                let source_pack = &packs[*pack_index].root;
                let requester = format!(
                    "{} 绑定的 `{block_name}.{face_name}` -> `{material}`",
                    source_pack.display()
                );
                match resolve_material(material, &requester, &mut tiles) {
                    Ok(layer_idx) => {
                        if tiles[layer_idx].has_opacity && !allows_opacity {
                            let msg = format!(
                                "{requester}: 方块 `{block_name}` 不允许透明或裁剪材质，但 `textures/{material}/basecolor.png` 含有 Alpha < 255 的像素"
                            );
                            if strict {
                                return Err(msg);
                            }
                            log::warn!("{msg}");
                            failed_decodes += 1;
                            0
                        } else {
                            bound_faces += 1;
                            layer_idx
                        }
                    }
                    Err(err) => {
                        if strict {
                            return Err(err);
                        }
                        log::warn!("{err}");
                        failed_decodes += 1;
                        0
                    }
                }
            }
            None => {
                missing_bindings += 1;
                0
            }
        };

        let layer = match (layer, block_id) {
            (0, Some(id)) if block::accepts_opacity(id) => {
                *defaults.entry(id).or_insert_with(|| {
                    tiles.push(Tile::transparent_fallback(id));
                    tiles.len() - 1
                })
            }
            _ => layer,
        };
        let tile = &tiles[layer];
        height_faces += usize::from(tile.has_height);
        normal_ao_faces += usize::from(tile.has_normal_ao);
        faces.push(FaceBinding {
            glass: block_id.is_some_and(block::is_glass) as u32,
            fallback: fallback_color(block_name, slot % 6),
            layer: layer as u32,
            resolution: tile.color.width(),
            height: tile.has_height as u32,
            normal_ao: tile.has_normal_ao as u32,
        });
    }

    // 2. 解析模型具名材质槽（与方块六面共享同一材质缓存与纹理层）。
    for name in custom {
        let has_any_file = SLOTS
            .iter()
            .any(|file| merged_files.contains_key(&format!("textures/{name}/{file}")));
        let layer = if has_any_file {
            if let Some(src) = merged_files.get(&format!("textures/{name}/basecolor.png"))
                && let Some(r) = reports
                    .iter_mut()
                    .find(|r| r.root == packs[src.pack_index].root)
            {
                r.bound_faces += 1;
            }
            let requester = format!("模型材质槽 `{name}`");
            match resolve_material(name, &requester, &mut tiles) {
                Ok(layer_idx) => {
                    bound_faces += 1;
                    layer_idx
                }
                Err(err) => {
                    if strict {
                        return Err(err);
                    }
                    log::warn!("{err}");
                    failed_decodes += 1;
                    0
                }
            }
        } else {
            missing_bindings += 1;
            0
        };

        let layer = if layer == 0 {
            if let Some(tile) = Tile::mesh_fallback(name) {
                tiles.push(tile);
                tiles.len() - 1
            } else {
                0
            }
        } else {
            layer
        };
        let tile = &tiles[layer];
        height_faces += usize::from(tile.has_height);
        normal_ao_faces += usize::from(tile.has_normal_ao);
        faces.push(FaceBinding {
            glass: 0,
            fallback: fallback_color("stone", 0),
            layer: layer as u32,
            resolution: tile.color.width(),
            height: tile.has_height as u32,
            normal_ao: tile.has_normal_ao as u32,
        });
    }

    let total_faces = faces.len();
    let size = tiles.iter().map(|t| t.color.width()).max().unwrap_or(16);
    let fit = |img: RgbaImage| {
        if img.width() == size {
            img
        } else {
            imageops::resize(&img, size, size, imageops::FilterType::Nearest)
        }
    };
    let report = MaterialReport {
        packs: reports,
        total_faces,
        bound_faces,
        fallback_faces: total_faces - bound_faces,
        missing_bindings,
        failed_decodes,
        layers: tiles.len(),
        tile_size: size,
        height_faces,
        normal_ao_faces,
    };
    let mut library = MaterialLibrary {
        colors: Vec::with_capacity(tiles.len()),
        normals: Vec::with_capacity(tiles.len()),
        surfaces: Vec::with_capacity(tiles.len()),
        emissives: Vec::with_capacity(tiles.len()),
        faces,
        report,
    };
    for t in tiles {
        library.colors.push(fit(t.color));
        library.normals.push(fit(t.normal));
        library.surfaces.push(fit(t.surface));
        library.emissives.push(fit(t.emissive));
    }
    Ok((library, stats))
}

struct DecodedPng {
    width: u32,
    color_type: ColorType,
    raw: Vec<u8>,
    source_pack: PathBuf,
    logical_path: String,
}

fn decode_material_set(
    material: &str,
    packs: &[OpenPack],
    merged_files: &HashMap<String, FileSource>,
    stats: &mut CompileStats,
) -> Result<Tile, String> {
    let mut load_slot = |slot_file: &str| -> Result<Option<DecodedPng>, String> {
        let key = format!("textures/{material}/{slot_file}");
        let Some(&FileSource { pack_index }) = merged_files.get(&key) else {
            return Ok(None);
        };
        let pack = &packs[pack_index];
        let bytes = pack::read_original_on(&pack.conn, &pack.root, &key)?;
        stats.files_read += 1;
        stats.bytes_read += bytes.len();
        let label = format!("{} -> {key}", pack.root.display());
        let width = pack::validate_png_bytes(&label, &bytes)?;
        let decoder = image::codecs::png::PngDecoder::new(Cursor::new(&bytes))
            .map_err(|e| format!("{label}: PNG 解码失败: {e}"))?;
        let color_type = decoder.color_type();
        let mut raw = vec![0u8; decoder.total_bytes() as usize];
        decoder
            .read_image(&mut raw)
            .map_err(|e| format!("{label}: PNG 像素读取失败: {e}"))?;
        Ok(Some(DecodedPng {
            width,
            color_type,
            raw,
            source_pack: pack.root.clone(),
            logical_path: key,
        }))
    };

    let basecolor = load_slot("basecolor.png")?.ok_or_else(|| {
        format!("材质 `{material}` 缺少入口基础色贴图 `textures/{material}/basecolor.png`")
    })?;
    let n = basecolor.width;

    let normal_map = load_slot("normal.png")?;
    let orm_map = load_slot("orm.png")?;
    let emissive_map = load_slot("emissive.png")?;
    let height_map = load_slot("height.png")?;
    let f0_map = load_slot("f0.png")?;

    for map in [
        normal_map.as_ref(),
        orm_map.as_ref(),
        emissive_map.as_ref(),
        height_map.as_ref(),
        f0_map.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if map.width != n {
            return Err(format!(
                "材质 `{material}` 跨包或同套贴图尺寸冲突：`{}`（来自 {}）为 {n}x{n}，`{}`（来自 {}）为 {}x{}",
                basecolor.logical_path,
                basecolor.source_pack.display(),
                map.logical_path,
                map.source_pack.display(),
                map.width,
                map.width
            ));
        }
    }

    let texels = (n * n) as usize;
    let base_rgba = extract_rgba_unpremultiplied(&basecolor, texels)?;
    let normal_xy = match &normal_map {
        Some(png) => Some(extract_tangent_normal_xy(png, texels)?),
        None => None,
    };
    let orm_rgb = match &orm_map {
        Some(png) => Some(extract_rgb_required(
            png,
            texels,
            "orm.png 需要线性 RGB 贴图（R=AO, G=Roughness, B=Metallic）",
        )?),
        None => None,
    };
    let emissive_rgb = match &emissive_map {
        Some(png) => Some(extract_rgb_or_luma(png, texels)?),
        None => None,
    };
    let height_gray = match &height_map {
        Some(png) => Some(extract_strict_grayscale(
            png,
            texels,
            "height.png 需要线性灰度贴图",
        )?),
        None => None,
    };
    let f0_gray = match &f0_map {
        Some(png) => Some(extract_strict_grayscale(
            png,
            texels,
            "f0.png 需要线性灰度贴图",
        )?),
        None => None,
    };

    let mut color = RgbaImage::new(n, n);
    let mut normal = RgbaImage::new(n, n);
    let mut surface = RgbaImage::new(n, n);
    let mut emissive = RgbaImage::new(n, n);
    let mut has_opacity = false;
    let mut has_height = false;
    let mut has_normal_ao = false;

    for (idx, (((cp, np), sp), ep)) in color
        .pixels_mut()
        .zip(normal.pixels_mut())
        .zip(surface.pixels_mut())
        .zip(emissive.pixels_mut())
        .enumerate()
    {
        let rgba = base_rgba[idx];
        has_opacity |= rgba[3] < 255;
        *cp = Rgba(rgba);

        let [nx, ny_wgpu] = normal_xy.as_ref().map_or([128, 128], |v| v[idx]);
        let [ao, rough, metal] = orm_rgb.as_ref().map_or([255, 128, 0], |v| v[idx]);
        let h = height_gray.as_ref().map_or(128, |v| v[idx]);
        let f0 = f0_gray.as_ref().map_or(10, |v| v[idx]);
        let [er, eg, eb] = emissive_rgb.as_ref().map_or([0, 0, 0], |v| v[idx]);

        has_height |= h != 128;
        has_normal_ao |= nx != 128 || ny_wgpu != 128 || ao != 255;

        *np = Rgba([nx, ny_wgpu, ao, h]);
        *sp = Rgba([roughness_byte_to_smoothness(rough), f0, metal, 0]);
        *ep = Rgba([er, eg, eb, 255]);
    }

    stats.materials_decoded += 1;
    Ok(Tile {
        color,
        normal,
        surface,
        emissive,
        has_height,
        has_normal_ao,
        has_opacity,
    })
}

fn extract_rgba_unpremultiplied(png: &DecodedPng, texels: usize) -> Result<Vec<[u8; 4]>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::Rgba8 => {
            for px in png.raw.chunks_exact(4) {
                out.push([px[0], px[1], px[2], px[3]]);
            }
        }
        ColorType::Rgb8 => {
            for px in png.raw.chunks_exact(3) {
                out.push([px[0], px[1], px[2], 255]);
            }
        }
        ColorType::La8 => {
            for px in png.raw.chunks_exact(2) {
                out.push([px[0], px[0], px[0], px[1]]);
            }
        }
        ColorType::L8 => {
            for &l in &png.raw {
                out.push([l, l, l, 255]);
            }
        }
        other => {
            return Err(format!(
                "{} -> {}: 不支持的色彩格式 {other:?}",
                png.source_pack.display(),
                png.logical_path
            ));
        }
    }
    Ok(out)
}

fn extract_tangent_normal_xy(png: &DecodedPng, texels: usize) -> Result<Vec<[u8; 2]>, String> {
    let rgb = extract_rgb_required(
        png,
        texels,
        "normal.png 需要线性 RGB 切线空间法线贴图（+X 右、+Y 上、+Z 外）",
    )?;
    let mut out = Vec::with_capacity(texels);
    for [nx, ny_up, nz] in rgb {
        if nz < 127 {
            return Err(format!(
                "{} -> {}: 法线贴图 Z 分量 ({nz}) 指向表面内部，请检查 +Z 朝外约定",
                png.source_pack.display(),
                png.logical_path
            ));
        }
        // 标准原图保持 +Y 向上不变；仅在编译进 wgpu 顶行优先 UV 数组时翻转一次 Y→V。
        let ny_wgpu = if ny_up == 128 { 128 } else { 255 - ny_up };
        out.push([nx, ny_wgpu]);
    }
    Ok(out)
}

fn extract_rgb_required(
    png: &DecodedPng,
    texels: usize,
    reason: &str,
) -> Result<Vec<[u8; 3]>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::Rgb8 => {
            for px in png.raw.chunks_exact(3) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        ColorType::Rgba8 => {
            for px in png.raw.chunks_exact(4) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        _ => {
            return Err(format!(
                "{} -> {}: {reason}",
                png.source_pack.display(),
                png.logical_path
            ));
        }
    }
    Ok(out)
}

fn extract_rgb_or_luma(png: &DecodedPng, texels: usize) -> Result<Vec<[u8; 3]>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::Rgb8 => {
            for px in png.raw.chunks_exact(3) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        ColorType::Rgba8 => {
            for px in png.raw.chunks_exact(4) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        ColorType::L8 => {
            for &l in &png.raw {
                out.push([l, l, l]);
            }
        }
        ColorType::La8 => {
            for px in png.raw.chunks_exact(2) {
                out.push([px[0], px[0], px[0]]);
            }
        }
        other => {
            return Err(format!(
                "{} -> {}: 不支持的色彩格式 {other:?}",
                png.source_pack.display(),
                png.logical_path
            ));
        }
    }
    Ok(out)
}

fn extract_strict_grayscale(
    png: &DecodedPng,
    texels: usize,
    reason: &str,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::L8 => out.extend_from_slice(&png.raw),
        ColorType::La8 => {
            for px in png.raw.chunks_exact(2) {
                out.push(px[0]);
            }
        }
        ColorType::Rgb8 => {
            for px in png.raw.chunks_exact(3) {
                if px[0] != px[1] || px[1] != px[2] {
                    return Err(format!(
                        "{} -> {}: {reason}（检测到非等灰彩色 RGB 像素 {:?}）",
                        png.source_pack.display(),
                        png.logical_path,
                        px
                    ));
                }
                out.push(px[0]);
            }
        }
        ColorType::Rgba8 => {
            for px in png.raw.chunks_exact(4) {
                if px[0] != px[1] || px[1] != px[2] {
                    return Err(format!(
                        "{} -> {}: {reason}（检测到非等灰彩色 RGBA 像素 {:?}）",
                        png.source_pack.display(),
                        png.logical_path,
                        &px[..3]
                    ));
                }
                out.push(px[0]);
            }
        }
        other => {
            return Err(format!(
                "{} -> {}: 不支持的色彩格式 {other:?}",
                png.source_pack.display(),
                png.logical_path
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
