//! 资产公共协议阶段二：v2 资源包的材质编译（2B 具名套装 + 2C 标准 glTF 材质）。
//!
//! 规则（见 `docs/game/asset-protocol.md`）：
//! 1. 资源包组合由 [`PackSet`] 固定读取快照；先合并逻辑路径与面绑定，再只读取最终胜出的原件；
//! 2. 文件覆盖与面绑定独立合并：`faces` 模式下显式空材质名清除下层绑定并回到内置回退，绝不回查下层包；
//! 3. 具名材质套装以 `textures/<材质>/basecolor.png` 为入口，同套内继承与覆盖的 PNG 尺寸必须一致；
//!    六类 PNG 按用途解码：`basecolor`（未预乘 Alpha）、`normal`（仅翻转一次 Y→V）、
//!    `orm`（R=AO、G=Roughness、B=Metallic）、彩色 `emissive`、灰度 `height` 与独立 `f0`；
//! 4. 标准 glTF 材质只按其自身的纹理槽与因子解释：相对 URI 以 `models/blocks/` 为基准、内嵌 PNG
//!    取自 GLB；因子在线性域相乘，未声明的因子取 glTF 规范默认值；绝不与同名具名套装合并。

use super::{
    FaceBinding, MaterialLibrary, MaterialReport, PackReport, PackStatus, mipmap,
    source::{
        BlockBindingRecord, FACE_NAMES, FaceAction, Tile, fallback_color,
        roughness_byte_to_smoothness,
    },
};
use crate::{
    assets::pack::{self, PackError, PackSet, SkippedPack},
    world::block::{self, ImageSource, MaterialSource, MeshMaterial, StandardMaterial},
};
use image::{ColorType, Rgba, RgbaImage, imageops};
use rusqlite::Connection;
#[cfg(test)]
use std::path::PathBuf;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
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

#[derive(Clone)]
struct BoundFace {
    material: String,
    member: usize,
}

#[cfg(test)]
fn compile_strict(
    blocks: &[&str],
    roots: &[PathBuf],
    custom: &[MeshMaterial],
) -> Result<(MaterialLibrary, CompileStats), String> {
    let (set, _) = PackSet::open(roots, true)?;
    compile_set(blocks, &set, &[], custom).map_err(|error| error.reason)
}

/// 从固定快照的资源包组合编译材质。`skipped` 只用于报告被隔离的包。
pub fn compile_set(
    blocks: &[&str],
    set: &PackSet,
    skipped: &[SkippedPack],
    custom: &[MeshMaterial],
) -> Result<(MaterialLibrary, CompileStats), PackError> {
    let mut bindings = Vec::with_capacity(set.members().len());
    for (index, member) in set.members().iter().enumerate() {
        bindings.push(
            read_block_bindings(&member.conn, &member.root)
                .map_err(|reason| PackError::at(index, reason))?,
        );
    }
    let mut bound = vec![0usize; set.members().len()];
    let face_bindings = merge_face_bindings(blocks, &bindings);
    let (mut library, stats) = build_library(blocks, custom, set, &face_bindings, &mut bound)?;
    let mut packs: Vec<PackReport> = set
        .members()
        .iter()
        .zip(bound)
        .map(|(member, bound_faces)| PackReport {
            root: member.root.clone(),
            status: PackStatus::Loaded,
            bound_faces,
        })
        .collect();
    packs.extend(skipped.iter().map(|s| PackReport {
        root: s.root.clone(),
        status: PackStatus::Skipped(s.reason.clone()),
        bound_faces: 0,
    }));
    library.report.packs = packs;
    Ok((library, stats))
}

fn read_block_bindings(conn: &Connection, root: &Path) -> Result<Vec<BlockBindingRecord>, String> {
    let table = |name: &str| -> Result<bool, String> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [name],
            |r| r.get(0),
        )
        .map_err(|e| format!("{}: 检查 {name} 失败: {e}", root.display()))
    };
    if !table("block_roster")? {
        if table("block_faces")? {
            return Err(format!(
                "{}: block_faces 缺少对应的 block_roster 表",
                root.display()
            ));
        }
        return Ok(Vec::new());
    }
    let mut faces_by_block: HashMap<String, HashMap<String, String>> = HashMap::new();
    if table("block_faces")? {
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
            let faces = faces_by_block.entry(block_id.clone()).or_default();
            if faces.contains_key(&face) {
                return Err(format!("{}: `{block_id}.{face}` 重复绑定", root.display()));
            }
            faces.insert(face, material);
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
    let mut seen = HashSet::new();
    for row in rows {
        let (id, mode, all_material) = row.map_err(|e| format!("{}: {e}", root.display()))?;
        if id.trim().is_empty() || !seen.insert(id.clone()) {
            return Err(format!(
                "{}: block_roster 的方块名 `{id}` 为空或重复",
                root.display()
            ));
        }
        if mode != "all" && mode != "faces" {
            return Err(format!(
                "{}: 方块 `{id}` 的绑定模式 `{mode}` 无效",
                root.display()
            ));
        }
        let faces = faces_by_block.remove(&id).unwrap_or_default();
        let active = if mode == "all" {
            !all_material.trim().is_empty()
        } else {
            !faces.is_empty()
        };
        if active && !block::material_names().any(|name| name == id) {
            return Err(format!(
                "{}: 方块 `{id}` 不在可绑定的材质名单中",
                root.display()
            ));
        }
        blocks.push(BlockBindingRecord {
            id,
            mode,
            all_material,
            faces,
        });
    }
    if let Some(id) = faces_by_block.keys().next() {
        return Err(format!(
            "{}: block_faces 的方块 `{id}` 不在 block_roster 中",
            root.display()
        ));
    }
    Ok(blocks)
}

fn merge_face_bindings(
    blocks: &[&str],
    bindings: &[Vec<BlockBindingRecord>],
) -> Vec<Option<BoundFace>> {
    let mut merged: Vec<Option<BoundFace>> = vec![None; blocks.len() * 6];
    for (member, records) in bindings.iter().enumerate() {
        for record in records {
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
                    // 显式清空直接切断下层继承，后续不再回查下层包。
                    FaceAction::Clear => *slot = None,
                    FaceAction::Bind(material) => {
                        *slot = Some(BoundFace {
                            material: material.to_owned(),
                            member,
                        });
                    }
                }
            }
        }
    }
    merged
}

fn build_library(
    blocks: &[&str],
    custom: &[MeshMaterial],
    set: &PackSet,
    face_bindings: &[Option<BoundFace>],
    bound: &mut [usize],
) -> Result<(MaterialLibrary, CompileStats), PackError> {
    let mut images = PngCache::default();
    let mut tiles = vec![Tile::missing()];
    let mut defaults: HashMap<block::BlockId, usize> = HashMap::new();
    // 只缓存具名套装；标准 glTF 材质已由内容库按完整描述去重，不按名字共享。
    let mut named_cache: HashMap<String, usize> = HashMap::new();

    let mut faces = Vec::with_capacity(blocks.len() * 6 + custom.len());
    let mut bound_faces = 0usize;
    let mut height_faces = 0usize;
    let mut normal_ao_faces = 0usize;

    let mut resolve_named = |material: &str,
                             requester: &str,
                             tiles: &mut Vec<Tile>,
                             images: &mut PngCache|
     -> Result<usize, PackError> {
        if let Some(&cached) = named_cache.get(material) {
            return Ok(cached);
        }
        let tile = decode_named_set(material, set, images).map_err(|e| e.context(requester))?;
        let layer = tiles.len();
        tiles.push(tile);
        named_cache.insert(material.to_owned(), layer);
        Ok(layer)
    };

    // 1. 普通方块六面绑定。
    for (slot, bound_face) in face_bindings.iter().enumerate() {
        let block_name = blocks[slot / 6];
        let face_name = FACE_NAMES[slot % 6];
        let block_id = block::id_named(block_name);
        let allows_opacity = block_id.is_some_and(block::accepts_opacity);

        let layer = match bound_face {
            Some(BoundFace { material, member }) => {
                let requester = format!(
                    "{} 绑定的 `{block_name}.{face_name}` -> `{material}`",
                    set.members()[*member].root.display()
                );
                let key = format!("textures/{material}/basecolor.png");
                let source = set.source(&key).ok_or_else(|| {
                    PackError::at(*member, format!("{requester}: 缺少入口基础色贴图 `{key}`"))
                })?;
                let layer = resolve_named(material, &requester, &mut tiles, &mut images)?;
                if tiles[layer].has_opacity && !allows_opacity {
                    return Err(PackError {
                        member: (source == *member).then_some(source),
                        reason: format!(
                            "{requester}: 方块不允许透明或裁剪材质，但 `{}` 含有 Alpha < 255 的像素",
                            set.label(&key)
                        ),
                    });
                }
                bound[*member] += 1;
                bound_faces += 1;
                layer
            }
            None => 0,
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

    // 2. 模型材质槽：具名套装与方块六面共享缓存与纹理层；标准 glTF 材质独立编译。
    for material in custom {
        let name = material.name.as_str();
        let layer = match &material.source {
            MaterialSource::Named => {
                let has_any_file = SLOTS
                    .iter()
                    .any(|file| set.contains(&format!("textures/{name}/{file}")));
                let layer = if has_any_file {
                    if let Some(member) = set.source(&format!("textures/{name}/basecolor.png")) {
                        bound[member] += 1;
                    }
                    let layer = resolve_named(
                        name,
                        &format!("模型材质槽 `{name}`"),
                        &mut tiles,
                        &mut images,
                    )?;
                    bound_faces += 1;
                    layer
                } else {
                    0
                };
                if layer == 0
                    && let Some(tile) = Tile::mesh_fallback(name)
                {
                    tiles.push(tile);
                    tiles.len() - 1
                } else {
                    layer
                }
            }
            MaterialSource::Standard(standard) => {
                let mut load = |source: &ImageSource| -> Result<DecodedPng, PackError> {
                    match source {
                        ImageSource::Uri(uri) => {
                            let key = pack::resolve_block_model_uri(uri)?;
                            images.read(set, &key).map_err(|e| {
                                e.context(&format!("模型材质 `{name}` 引用的 `{uri}`"))
                            })
                        }
                        ImageSource::Embedded(bytes) => {
                            decode_png(&format!("模型材质 `{name}` 的内嵌图片"), bytes)
                                .map_err(Into::into)
                        }
                    }
                };
                let tile = decode_standard(name, standard, &mut load)?;
                images.stats.materials_decoded += 1;
                bound_faces += 1;
                tiles.push(tile);
                tiles.len() - 1
            }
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

    // A standalone map may be used directly by a glTF slot. Otherwise it is a named
    // overlay and needs a base image even when no block currently selects the set.
    for (index, member) in set.members().iter().enumerate() {
        for entry in &member.entries {
            let key = &entry.name;
            if !key.starts_with("textures/")
                || set.source(key) != Some(index)
                || images.files.contains_key(key)
                || key.ends_with("/basecolor.png")
            {
                continue;
            }
            let (dir, _) = key.rsplit_once('/').unwrap();
            let base = format!("{dir}/basecolor.png");
            if !set.contains(&base) {
                return Err(PackError::at(
                    index,
                    format!(
                        "{}: 增量贴图 `{key}` 缺少 `{base}`，请同时提供底包",
                        member.root.display()
                    ),
                ));
            }
        }
    }

    let limit = wgpu::Limits::default().max_texture_array_layers as usize;
    if tiles.len() > limit {
        return Err(format!(
            "资源包组合需要 {} 个纹理层，超过渲染上限 {limit}",
            tiles.len()
        )
        .into());
    }
    let stats = images.stats;
    drop(images);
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
        packs: Vec::new(),
        total_faces,
        bound_faces,
        fallback_faces: total_faces - bound_faces,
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

#[derive(Clone)]
pub(super) struct DecodedPng {
    width: u32,
    color_type: ColorType,
    raw: Arc<[u8]>,
    member: Option<usize>,
    /// 报告用：最终来源包与逻辑路径，或模型内嵌图片的描述。
    label: String,
}

pub(super) fn decode_png(label: &str, bytes: &[u8]) -> Result<DecodedPng, String> {
    let (width, color_type, raw) = pack::decode_png_bytes(label, bytes)?;
    Ok(DecodedPng {
        width,
        color_type,
        raw: raw.into(),
        member: None,
        label: label.to_owned(),
    })
}

// Cache pixels, not material interpretations: one ORM can feed several different glTF slots.
#[derive(Default)]
struct PngCache {
    files: HashMap<String, DecodedPng>,
    stats: CompileStats,
}

impl PngCache {
    fn read(&mut self, set: &PackSet, key: &str) -> Result<DecodedPng, PackError> {
        if let Some(png) = self.files.get(key) {
            return Ok(png.clone());
        }
        let member = set
            .source(key)
            .ok_or_else(|| format!("资源包组合中不存在 `{key}`"))?;
        let bytes = set
            .read(key)
            .map_err(|reason| PackError::at(member, reason))?;
        let mut png =
            decode_png(&set.label(key), &bytes).map_err(|reason| PackError::at(member, reason))?;
        png.member = Some(member);
        self.stats.files_read += 1;
        self.stats.bytes_read += bytes.len();
        self.files.insert(key.to_owned(), png.clone());
        Ok(png)
    }
}

impl DecodedPng {
    fn error(&self, reason: String) -> PackError {
        PackError {
            member: self.member,
            reason,
        }
    }

    fn check_size(&self, first: &Self, material: &str) -> Result<(), PackError> {
        if self.width != first.width {
            return Err(PackError {
                member: self.member.filter(|_| self.member == first.member),
                reason: format!(
                    "材质 `{material}` 贴图尺寸冲突：`{}` 为 {}x{}，`{}` 为 {}x{}",
                    first.label, first.width, first.width, self.label, self.width, self.width
                ),
            });
        }
        Ok(())
    }
}

fn decode_named_set(
    material: &str,
    set: &PackSet,
    images: &mut PngCache,
) -> Result<Tile, PackError> {
    let mut load_slot = |slot_file: &str| -> Result<Option<DecodedPng>, PackError> {
        let key = format!("textures/{material}/{slot_file}");
        if !set.contains(&key) {
            return Ok(None);
        }
        images.read(set, &key).map(Some)
    };

    let basecolor = load_slot("basecolor.png")?.ok_or_else(|| {
        let mut sources = SLOTS
            .iter()
            .filter_map(|file| set.source(&format!("textures/{material}/{file}")));
        PackError {
            member: sources.next().filter(|first| sources.all(|i| i == *first)),
            reason: format!(
                "材质 `{material}` 缺少入口基础色贴图 `textures/{material}/basecolor.png`"
            ),
        }
    })?;
    let n = basecolor.width;
    let normal_map = load_slot("normal.png")?;
    let orm_map = load_slot("orm.png")?;
    let emissive_map = load_slot("emissive.png")?;
    let height_map = load_slot("height.png")?;
    let f0_map = load_slot("f0.png")?;

    for map in [&normal_map, &orm_map, &emissive_map, &height_map, &f0_map]
        .into_iter()
        .flatten()
    {
        map.check_size(&basecolor, material)?;
    }

    let texels = (n * n) as usize;
    let base_rgba = extract_rgba_unpremultiplied(&basecolor, texels)?;
    let normal_xy = normal_map
        .as_ref()
        .map(|png| extract_tangent_normal_xy(png, texels).map_err(|e| png.error(e)))
        .transpose()?;
    let orm_rgb = orm_map
        .as_ref()
        .map(|png| {
            extract_rgb_required(
                png,
                texels,
                "orm.png 需要线性 RGB 贴图（R=AO, G=Roughness, B=Metallic）",
            )
            .map_err(|e| png.error(e))
        })
        .transpose()?;
    let emissive_rgb = emissive_map
        .as_ref()
        .map(|png| extract_rgb_or_luma(png, texels))
        .transpose()?;
    let height_gray = height_map
        .as_ref()
        .map(|png| {
            extract_strict_grayscale(png, texels, "height.png 需要线性灰度贴图")
                .map_err(|e| png.error(e))
        })
        .transpose()?;
    let f0_gray = f0_map
        .as_ref()
        .map(|png| {
            extract_strict_grayscale(png, texels, "f0.png 需要线性灰度贴图")
                .map_err(|e| png.error(e))
        })
        .transpose()?;

    let mut tile = blank_tile(n);
    for idx in 0..texels {
        let rgba = base_rgba[idx];
        let [nx, ny_wgpu] = normal_xy.as_ref().map_or([128, 128], |v| v[idx]);
        let [ao, rough, metal] = orm_rgb.as_ref().map_or([255, 128, 0], |v| v[idx]);
        let h = height_gray.as_ref().map_or(128, |v| v[idx]);
        let f0 = f0_gray.as_ref().map_or(10, |v| v[idx]);
        let [er, eg, eb] = emissive_rgb.as_ref().map_or([0, 0, 0], |v| v[idx]);
        tile.put(
            idx,
            rgba,
            [nx, ny_wgpu, ao, h],
            [roughness_byte_to_smoothness(rough), f0, metal, 0],
            [er, eg, eb],
        );
    }
    images.stats.materials_decoded += 1;
    Ok(tile)
}

/// 按 glTF 2.0 金属度-粗糙度规范编译一个标准材质。`load` 负责取得并解码引用的 PNG。
pub(super) fn decode_standard(
    name: &str,
    m: &StandardMaterial,
    load: &mut dyn FnMut(&ImageSource) -> Result<DecodedPng, PackError>,
) -> Result<Tile, PackError> {
    let mut fetch = |source: &Option<ImageSource>| source.as_ref().map(&mut *load).transpose();
    let base = fetch(&m.base_color)?;
    let mr = fetch(&m.metallic_roughness)?;
    let normal = fetch(&m.normal)?;
    let occlusion = fetch(&m.occlusion)?;
    let emissive = fetch(&m.emissive)?;

    let present: Vec<&DecodedPng> = [&base, &mr, &normal, &occlusion, &emissive]
        .into_iter()
        .flatten()
        .collect();
    // 纯因子材质没有贴图，使用最小的合法图层尺寸。
    let n = present.first().map_or(16, |p| p.width);
    if let Some((first, rest)) = present.split_first() {
        for png in rest {
            png.check_size(first, name)?;
        }
    }
    let texels = (n * n) as usize;
    let base_px = base
        .as_ref()
        .map(|p| extract_rgba_unpremultiplied(p, texels))
        .transpose()?;
    let mr_px = mr
        .as_ref()
        .map(|p| {
            extract_rgb_required(
                p,
                texels,
                "metallicRoughnessTexture 需要线性 RGB 贴图（G=Roughness, B=Metallic）",
            )
            .map_err(|e| p.error(e))
        })
        .transpose()?;
    let normal_px = normal
        .as_ref()
        .map(|p| {
            extract_rgb_required(p, texels, "normalTexture 需要线性 RGB 切线空间法线贴图")
                .map_err(|e| p.error(e))
        })
        .transpose()?;
    let occlusion_px = occlusion
        .as_ref()
        .map(|p| extract_rgb_or_luma(p, texels))
        .transpose()?;
    let emissive_px = emissive
        .as_ref()
        .map(|p| extract_rgb_or_luma(p, texels))
        .transpose()?;

    let lin = mipmap::srgb_to_linear;
    let enc = mipmap::linear_to_srgb;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let unit = |b: u8| f32::from(b) / 255.0;
    let [fr, fg, fb, fa] = m.base_color_factor;
    let [er, eg, eb] = m.emissive_factor;

    let mut tile = blank_tile(n);
    for idx in 0..texels {
        let [r, g, b, a] = base_px.as_ref().map_or([255; 4], |v| v[idx]);
        let alpha = if m.alpha_mask {
            byte(unit(a) * fa)
        } else {
            255
        };
        let color = [enc(lin(r) * fr), enc(lin(g) * fg), enc(lin(b) * fb), alpha];

        let [nx, ny] = match &normal_px {
            Some(v) => {
                let [x, y, z] = v[idx];
                if z < 127 {
                    let png = normal.as_ref().expect("normal pixels require a normal map");
                    return Err(png.error(format!(
                        "模型材质 `{name}` 的法线贴图 `{}` Z 分量 ({z}) 指向表面内部",
                        png.label
                    )));
                }
                encode_gltf_normal(x, y, z, m.normal_scale)
            }
            None => [128, 128],
        };
        let ao = occlusion_px.as_ref().map_or(255, |v| {
            byte(1.0 + m.occlusion_strength * (unit(v[idx][0]) - 1.0))
        });
        let (rough, metal) = match &mr_px {
            Some(v) => {
                let [_, g, b] = v[idx];
                (unit(g) * m.roughness_factor, unit(b) * m.metallic_factor)
            }
            None => (m.roughness_factor, m.metallic_factor),
        };
        let emission = match &emissive_px {
            Some(v) => {
                let [x, y, z] = v[idx];
                [lin(x) * er, lin(y) * eg, lin(z) * eb]
            }
            None => [er, eg, eb],
        };
        tile.put(
            idx,
            color,
            [nx, ny, ao, 128],
            // glTF 没有独立 F0：电介质固定 0.04（字节 10），高度视差不启用。
            [
                roughness_byte_to_smoothness(byte(rough)),
                10,
                byte(metal),
                0,
            ],
            emission.map(enc),
        );
    }
    Ok(tile)
}

/// glTF 法线贴图同为 +X 右、+Y 上；缩放 1 时原样保留字节，只翻转一次 Y→V。
fn encode_gltf_normal(x: u8, y: u8, z: u8, scale: f32) -> [u8; 2] {
    let flip = |y_up: u8| if y_up == 128 { 128 } else { 255 - y_up };
    if (scale - 1.0).abs() < 1e-6 {
        return [x, flip(y)];
    }
    let decode = |b: u8| f32::from(b) / 255.0 * 2.0 - 1.0;
    let v = glam::Vec3::new(decode(x) * scale, decode(y) * scale, decode(z))
        .normalize_or(glam::Vec3::Z);
    let encode = |c: f32| (128.0 + c * 127.0).round().clamp(0.0, 255.0) as u8;
    [encode(v.x), flip(encode(v.y))]
}

fn blank_tile(n: u32) -> Tile {
    Tile {
        color: RgbaImage::new(n, n),
        normal: RgbaImage::new(n, n),
        surface: RgbaImage::new(n, n),
        emissive: RgbaImage::new(n, n),
        has_height: false,
        has_normal_ao: false,
        has_opacity: false,
    }
}

impl Tile {
    fn put(
        &mut self,
        idx: usize,
        color: [u8; 4],
        normal: [u8; 4],
        surface: [u8; 4],
        emissive: [u8; 3],
    ) {
        let n = self.color.width();
        let (x, y) = (idx as u32 % n, idx as u32 / n);
        self.has_opacity |= color[3] < 255;
        self.has_height |= normal[3] != 128;
        self.has_normal_ao |= normal[0] != 128 || normal[1] != 128 || normal[2] != 255;
        self.color.put_pixel(x, y, Rgba(color));
        self.normal.put_pixel(x, y, Rgba(normal));
        self.surface.put_pixel(x, y, Rgba(surface));
        let [r, g, b] = emissive;
        self.emissive.put_pixel(x, y, Rgba([r, g, b, 255]));
    }
}

fn extract_rgba_unpremultiplied(png: &DecodedPng, texels: usize) -> Result<Vec<[u8; 4]>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::Rgba8 => out.extend(png.raw.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]])),
        ColorType::Rgb8 => out.extend(png.raw.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255])),
        ColorType::La8 => out.extend(png.raw.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]])),
        ColorType::L8 => out.extend(png.raw.iter().map(|&l| [l, l, l, 255])),
        other => return Err(format!("{}: 不支持的色彩格式 {other:?}", png.label)),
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
                "{}: 法线贴图 Z 分量 ({nz}) 指向表面内部，请检查 +Z 朝外约定",
                png.label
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
        ColorType::Rgb8 => out.extend(png.raw.chunks_exact(3).map(|p| [p[0], p[1], p[2]])),
        ColorType::Rgba8 => out.extend(png.raw.chunks_exact(4).map(|p| [p[0], p[1], p[2]])),
        _ => return Err(format!("{}: {reason}", png.label)),
    }
    Ok(out)
}

fn extract_rgb_or_luma(png: &DecodedPng, texels: usize) -> Result<Vec<[u8; 3]>, String> {
    let mut out = Vec::with_capacity(texels);
    match png.color_type {
        ColorType::Rgb8 => out.extend(png.raw.chunks_exact(3).map(|p| [p[0], p[1], p[2]])),
        ColorType::Rgba8 => out.extend(png.raw.chunks_exact(4).map(|p| [p[0], p[1], p[2]])),
        ColorType::L8 => out.extend(png.raw.iter().map(|&l| [l, l, l])),
        ColorType::La8 => out.extend(png.raw.chunks_exact(2).map(|p| [p[0], p[0], p[0]])),
        other => return Err(format!("{}: 不支持的色彩格式 {other:?}", png.label)),
    }
    Ok(out)
}

fn extract_strict_grayscale(
    png: &DecodedPng,
    texels: usize,
    reason: &str,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(texels);
    let gray = |px: &[u8]| -> Result<u8, String> {
        if px[0] != px[1] || px[1] != px[2] {
            return Err(format!(
                "{}: {reason}（检测到非等灰彩色像素 {:?}）",
                png.label,
                &px[..3]
            ));
        }
        Ok(px[0])
    };
    match png.color_type {
        ColorType::L8 => out.extend_from_slice(&png.raw),
        ColorType::La8 => out.extend(png.raw.chunks_exact(2).map(|p| p[0])),
        ColorType::Rgb8 => {
            for px in png.raw.chunks_exact(3) {
                out.push(gray(px)?);
            }
        }
        ColorType::Rgba8 => {
            for px in png.raw.chunks_exact(4) {
                out.push(gray(px)?);
            }
        }
        other => return Err(format!("{}: 不支持的色彩格式 {other:?}", png.label)),
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
