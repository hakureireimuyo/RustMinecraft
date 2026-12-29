//! Read SQLite material databases directly into GPU texture array layers without PNG transcoding.
//!
//! 材质层只负责"方块名 → 槽位"与原始二进制通道解码，方块定义归世界层。

use super::{FaceBinding, MaterialLibrary, MaterialReport, PackReport, PackStatus, schema};
use image::{Rgba, RgbaImage, imageops};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
/// Indexed in WGSL face order: 0=+X(right), 1=-X(left), 2=+Y_mc/+Z_bl(top), 3=bottom, 4=front, 5=back.
pub(super) const FACE_NAMES: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];

enum ChannelGrid<const K: usize> {
    Constant([u8; K]),
    Texture(Vec<u8>),
}

impl<const K: usize> ChannelGrid<K> {
    fn at(&self, texel: usize) -> [u8; K] {
        match self {
            Self::Constant(value) => *value,
            Self::Texture(bytes) => bytes[texel * K..(texel + 1) * K]
                .try_into()
                .expect("validated channel byte slice"),
        }
    }

    fn differs(&self, neutral: [u8; K]) -> bool {
        match self {
            Self::Constant(value) => *value != neutral,
            Self::Texture(_) => true,
        }
    }

    fn decode(
        material: &str,
        channel: &str,
        resolution: u32,
        raw: Option<&RawChannel>,
        neutral: [u8; K],
    ) -> Result<Self> {
        let Some(raw) = raw else {
            return Err(format!("material `{material}` missing channel `{channel}`").into());
        };
        match raw.state.as_str() {
            "default" | "constant" => {
                let value: [u8; K] = raw.const_value.as_slice().try_into().map_err(|_| {
                    format!(
                        "{material}.{channel}: expected {K} const_value bytes, got {}",
                        raw.const_value.len()
                    )
                })?;
                if raw.state == "default" && value != neutral {
                    return Err(format!(
                        "{material}.{channel}: default state value {:?} != neutral {:?}",
                        value, neutral
                    )
                    .into());
                }
                Ok(Self::Constant(value))
            }
            "texture" => {
                let blob = raw
                    .data_blob
                    .as_deref()
                    .ok_or_else(|| format!("{material}.{channel}: missing texture data_blob"))?;
                let expected = (resolution as usize)
                    .saturating_mul(resolution as usize)
                    .saturating_mul(K);
                let bytes = schema::decompress_grid(blob, expected)
                    .map_err(|err| format!("{material}.{channel}: {err}"))?;
                Ok(Self::Texture(bytes))
            }
            other => Err(format!("{material}.{channel}: unknown state `{other}`").into()),
        }
    }
}

struct RawChannel {
    state: String,
    const_value: Vec<u8>,
    data_blob: Option<Vec<u8>>,
}

struct MaterialRecord {
    resolution: u32,
    channels: HashMap<String, RawChannel>,
}

pub(super) struct BlockBindingRecord {
    pub(super) id: String,
    pub(super) mode: String,
    pub(super) all_material: String,
    pub(super) faces: HashMap<String, String>,
}

#[derive(Clone, Copy)]
pub(super) enum FaceAction<'a> {
    Unchanged,
    Clear,
    Bind(&'a str),
}

impl BlockBindingRecord {
    /// Unassigned blocks or omitted face rows preserve lower-priority packs;
    /// an explicit empty face row in `faces` mode clears to solid fallback color.
    pub(super) fn resolved_faces(&self) -> [FaceAction<'_>; 6] {
        if self.mode == "faces" {
            if self.faces.is_empty() {
                return [FaceAction::Unchanged; 6];
            }
            let mut out = [FaceAction::Unchanged; 6];
            for (i, face) in FACE_NAMES.iter().enumerate() {
                out[i] = match self.faces.get(*face).map(|s| s.trim()) {
                    None => FaceAction::Unchanged,
                    Some("") => FaceAction::Clear,
                    Some(mat) => FaceAction::Bind(mat),
                };
            }
            out
        } else {
            let mat = self.all_material.trim();
            if mat.is_empty() {
                [FaceAction::Unchanged; 6]
            } else {
                [FaceAction::Bind(mat); 6]
            }
        }
    }
}

pub(super) struct Tile {
    pub(super) color: RgbaImage,
    pub(super) normal: RgbaImage,
    pub(super) surface: RgbaImage,
    pub(super) emissive: RgbaImage,
    pub(super) has_height: bool,
    pub(super) has_normal_ao: bool,
    pub(super) has_opacity: bool,
}

pub(super) fn roughness_byte_to_smoothness(byte: u8) -> u8 {
    // Neutral authoring roughness 128 represents 0.5 -> smoothness 75.
    let r = if byte == 128 {
        0.5_f32
    } else {
        f32::from(byte) / 255.0
    };
    ((1.0 - r.sqrt()) * 255.0).round().clamp(0.0, 255.0) as u8
}

impl Tile {
    pub(super) fn missing() -> Self {
        let pixel = |rgba| RgbaImage::from_pixel(1, 1, Rgba(rgba));
        Self {
            color: pixel([128, 128, 128, 255]),
            normal: pixel([128, 128, 255, 128]),
            surface: pixel([75, 10, 0, 0]),
            emissive: pixel([0, 0, 0, 255]),
            has_height: false,
            has_normal_ao: false,
            has_opacity: false,
        }
    }

    // Match the editable Blender starter tiles when no SQLite pack is installed.
    // Every named mesh material, including the entire torch, occupies one layer.
    pub(super) fn mesh_fallback(name: &str) -> Option<Self> {
        let rgb = match name {
            "torch" => [129, 79, 42],
            "stone_slab" => [124, 124, 126],
            "brick" => [151, 124, 101],
            "soot" => [61, 51, 48],
            "embers" => [247, 104, 33],
            "iron" => [104, 126, 144],
            "timber" => [146, 94, 56],
            _ => return None,
        };
        let emission = |y| match name {
            "torch" if y < 4 => 255,
            "embers" => 204,
            _ => 0,
        };
        Some(Self {
            color: RgbaImage::from_fn(16, 16, |_, y| {
                let [r, g, b] = if name == "torch" && y < 4 {
                    [255, 188, 75]
                } else {
                    rgb
                };
                Rgba([r, g, b, 255])
            }),
            surface: RgbaImage::from_fn(16, 16, |_, y| Rgba([75, 10, 0, emission(y)])),
            emissive: RgbaImage::from_fn(16, 16, |_, y| {
                let e = emission(y);
                if e == 0 {
                    Rgba([0, 0, 0, 255])
                } else {
                    let base = if name == "torch" && y < 4 {
                        [255, 188, 75]
                    } else {
                        rgb
                    };
                    let scale = f32::from(e) / 255.0;
                    let [er, eg, eb] = base.map(|c| {
                        super::mipmap::linear_to_srgb(super::mipmap::srgb_to_linear(c) * scale)
                    });
                    Rgba([er, eg, eb, 255])
                }
            }),
            ..Self::missing()
        })
    }

    pub(super) fn transparent_fallback(id: crate::world::block::BlockId) -> Self {
        use crate::world::block;
        let [r, g, b] = block::INFO[id as usize].color;
        let color = RgbaImage::from_fn(16, 16, |x, y| {
            let alpha = match id {
                block::OAK_LEAVES => {
                    // A repeatable 16x16 cutout shared by the colour and shadow passes.
                    let hash = (x + 16 * y).wrapping_mul(0x9e37_79b9);
                    if (hash ^ hash.rotate_left(13)) >> 30 == 0 {
                        0
                    } else {
                        255
                    }
                }
                _ if block::is_glass(id) => {
                    let edge = x == 0 || y == 0 || x == 15 || y == 15;
                    if edge {
                        108
                    } else if id == block::GLASS {
                        40
                    } else {
                        78
                    }
                }
                block::ICE => 116,
                _ => unreachable!(),
            };
            Rgba([r, g, b, alpha])
        });
        Self {
            color,
            has_opacity: true,
            ..Self::missing()
        }
    }

    fn decode(name: &str, record: &MaterialRecord) -> Result<Self> {
        let n = record.resolution;
        if !matches!(n, 16 | 32 | 64 | 128) {
            return Err(format!("{name}: unsupported tile resolution {n}").into());
        }
        let get = |key: &str| record.channels.get(key);
        let color_ch = ChannelGrid::<3>::decode(name, "color", n, get("color"), [128, 128, 128])?;
        let opacity_ch = ChannelGrid::<1>::decode(name, "opacity", n, get("opacity"), [255])?;
        let normal_ch =
            ChannelGrid::<2>::decode(name, "normal_xy", n, get("normal_xy"), [128, 128])?;
        let ao_ch = ChannelGrid::<1>::decode(name, "ao", n, get("ao"), [255])?;
        let height_ch = ChannelGrid::<1>::decode(name, "height", n, get("height"), [128])?;
        let roughness_ch = ChannelGrid::<1>::decode(name, "roughness", n, get("roughness"), [128])?;
        let metallic_ch = ChannelGrid::<1>::decode(name, "metallic", n, get("metallic"), [0])?;
        let f0_ch = ChannelGrid::<1>::decode(name, "f0", n, get("f0"), [10])?;
        let emissive_ch = ChannelGrid::<1>::decode(name, "emissive", n, get("emissive"), [0])?;

        let mut color = RgbaImage::new(n, n);
        let mut normal = RgbaImage::new(n, n);
        let mut surface = RgbaImage::new(n, n);
        let mut emissive = RgbaImage::new(n, n);
        let mut has_opacity = false;

        for (idx, (((cp, np), sp), ep)) in color
            .pixels_mut()
            .zip(normal.pixels_mut())
            .zip(surface.pixels_mut())
            .zip(emissive.pixels_mut())
            .enumerate()
        {
            let [r, g, b] = color_ch.at(idx);
            let [a] = opacity_ch.at(idx);
            has_opacity |= a < 255;
            *cp = Rgba([r, g, b, a]);

            let [nx, ny_up] = normal_ch.at(idx);
            // Canonical SQLite normal_xy stores authoring +Y up (128 neutral); wgpu UV +V goes down rows.
            let ny_wgpu = if ny_up == 128 { 128 } else { 255 - ny_up };
            let [ao] = ao_ch.at(idx);
            let [h] = height_ch.at(idx);
            *np = Rgba([nx, ny_wgpu, ao, h]);

            let [rough] = roughness_ch.at(idx);
            let [f0] = f0_ch.at(idx);
            let [metal] = metallic_ch.at(idx);
            let [em] = emissive_ch.at(idx);
            *sp = Rgba([roughness_byte_to_smoothness(rough), f0, metal, em]);
            if em == 0 {
                *ep = Rgba([0, 0, 0, 255]);
            } else {
                let scale = f32::from(em) / 255.0;
                let [er, eg, eb] = [r, g, b].map(|c| {
                    super::mipmap::linear_to_srgb(super::mipmap::srgb_to_linear(c) * scale)
                });
                *ep = Rgba([er, eg, eb, 255]);
            }
        }

        Ok(Self {
            color,
            normal,
            surface,
            emissive,
            has_height: height_ch.differs([128]),
            has_normal_ao: normal_ch.differs([128, 128]) || ao_ch.differs([255]),
            has_opacity,
        })
    }
}

struct Pack {
    root: PathBuf,
    blocks: Vec<BlockBindingRecord>,
    materials: HashMap<String, MaterialRecord>,
}

impl Pack {
    fn decode(&self, material: &str) -> Result<Tile> {
        let record = self
            .materials
            .get(material)
            .ok_or_else(|| format!("missing material `{material}`"))?;
        Tile::decode(material, record)
    }

    fn open(root: PathBuf) -> Result<Self> {
        if !root.is_file() {
            return Err(
                format!("expected SQLite material database file: {}", root.display()).into(),
            );
        }
        let conn = Connection::open_with_flags(
            &root,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        schema::verify_version(&conn, &root)?;

        let mut materials = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT name, resolution FROM materials")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
            })?;
            for row in rows {
                let (name, resolution) = row?;
                materials.insert(
                    name,
                    MaterialRecord {
                        resolution,
                        channels: HashMap::with_capacity(9),
                    },
                );
            }
        }
        {
            let mut stmt = conn.prepare(
                "SELECT material, channel, state, const_value, data_blob FROM material_channels",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Option<Vec<u8>>>(4)?,
                ))
            })?;
            for row in rows {
                let (mat_name, channel, state, const_value, data_blob) = row?;
                if let Some(mat) = materials.get_mut(&mat_name) {
                    mat.channels.insert(
                        channel,
                        RawChannel {
                            state,
                            const_value,
                            data_blob,
                        },
                    );
                }
            }
        }

        let mut faces_by_block: HashMap<String, HashMap<String, String>> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT block_id, face, material FROM block_faces")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (block_id, face, material) = row?;
                faces_by_block
                    .entry(block_id)
                    .or_default()
                    .insert(face, material);
            }
        }

        let mut blocks = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT block_id, mode, all_material FROM block_roster ORDER BY sort_order, block_id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, mode, all_material) = row?;
                let faces = faces_by_block.remove(&id).unwrap_or_default();
                blocks.push(BlockBindingRecord {
                    id,
                    mode,
                    all_material,
                    faces,
                });
            }
        }

        Ok(Self {
            root,
            blocks,
            materials,
        })
    }
}

impl MaterialLibrary {
    #[cfg(test)]
    pub fn load(blocks: &[&'static str], assets_root: &Path, extra: Option<&Path>) -> Result<Self> {
        let roots = discover_packs(assets_root, extra)?;
        Ok(Self::load_legacy(
            blocks,
            roots,
            extra,
            &crate::world::block::mesh_library().materials,
        )?)
    }

    pub(crate) fn load_legacy(
        blocks: &[&'static str],
        roots: Vec<PathBuf>,
        extra: Option<&Path>,
        custom: &[crate::world::block::MeshMaterial],
    ) -> std::result::Result<Self, String> {
        let library = Self::with_mesh_slots(blocks, roots, custom);
        for pack in &library.report.packs {
            if extra == Some(pack.root.as_path())
                && let PackStatus::Skipped(reason) = &pack.status
            {
                return Err(format!(
                    "显式指定的资源包 {} 无法使用: {reason}",
                    pack.root.display()
                ));
            }
        }
        let limit = wgpu::Limits::default().max_texture_array_layers as usize;
        if library.colors.len() > limit {
            return Err(format!(
                "材质包需要 {} 个纹理层，超过渲染上限 {limit}，请在 Blender 中复用材质",
                library.colors.len()
            ));
        }
        Ok(library)
    }

    #[cfg(test)]
    pub(crate) fn from_roots(blocks: &[&'static str], roots: Vec<PathBuf>) -> Self {
        Self::with_mesh_slots(
            blocks,
            roots,
            &crate::world::block::mesh_library().materials,
        )
    }

    fn with_mesh_slots(
        blocks: &[&'static str],
        roots: Vec<PathBuf>,
        custom: &[crate::world::block::MeshMaterial],
    ) -> Self {
        let mut packs = Vec::new();
        let mut reports = Vec::new();
        let mut slots: Vec<Vec<(usize, String)>> =
            vec![Vec::new(); blocks.len() * 6 + custom.len()];

        for root in roots {
            let pack = match Pack::open(root.clone()) {
                Ok(pack) => pack,
                Err(err) => {
                    log::warn!("Skipping material DB {}: {err}", root.display());
                    reports.push(PackReport {
                        root,
                        status: PackStatus::Skipped(err.to_string()),
                        bound_faces: 0,
                    });
                    continue;
                }
            };
            let mut pack_bound_faces = 0usize;
            for (i, material) in custom.iter().enumerate() {
                // 标准 glTF 材质只按自身描述编译，不会被同名的具名套装覆盖。
                if material.standard().is_none() && pack.materials.contains_key(&material.name) {
                    slots[blocks.len() * 6 + i].push((packs.len(), material.name.clone()));
                    pack_bound_faces += 1;
                }
            }
            for b in &pack.blocks {
                let resolved = b.resolved_faces();
                if resolved.iter().all(|a| matches!(a, FaceAction::Unchanged)) {
                    continue;
                }
                let Some(id) = blocks.iter().position(|name| *name == b.id) else {
                    continue;
                };
                for (face, action) in resolved.into_iter().enumerate() {
                    let slot = &mut slots[id * 6 + face];
                    match action {
                        FaceAction::Unchanged => {}
                        FaceAction::Clear => slot.clear(),
                        FaceAction::Bind(material) => {
                            slot.push((packs.len(), material.to_owned()));
                            pack_bound_faces += 1;
                        }
                    }
                }
            }
            log::info!(
                "SQLite 材质库已加载: {} ({} 个名单方块, {} 个面绑定)",
                root.display(),
                pack.blocks.len(),
                pack_bound_faces
            );
            reports.push(PackReport {
                root,
                status: PackStatus::Loaded,
                bound_faces: pack_bound_faces,
            });
            packs.push(pack);
        }

        let mut tiles = vec![Tile::missing()];
        let mut defaults = HashMap::new();
        let mut cache: HashMap<(usize, String), Option<usize>> = HashMap::new();
        let mut faces = Vec::new();
        let mut missing_bindings = 0usize;
        let mut failed_decodes = 0usize;
        let mut bound_faces = 0usize;
        let mut height_faces = 0usize;
        let mut normal_ao_faces = 0usize;

        for (slot, candidates) in slots.into_iter().enumerate() {
            let had_binding = !candidates.is_empty();
            let standard = slot
                .checked_sub(blocks.len() * 6)
                .and_then(|i| custom[i].standard().map(|m| (custom[i].name.as_str(), m)));
            let layer = if let Some((name, material)) = standard {
                // v1 库不提供逻辑路径；标准材质只能使用 GLB 内嵌的 PNG 或纯因子。
                let mut load = |source: &crate::world::block::ImageSource| {
                    match source {
                    crate::world::block::ImageSource::Embedded(bytes) => {
                        super::v2::decode_png(&format!("模型材质 `{name}` 的内嵌图片"), bytes)
                            .map_err(Into::into)
                    }
                    crate::world::block::ImageSource::Uri(uri) => Err(format!(
                        "模型材质 `{name}` 引用了 `{uri}`，v1 材质库无法解析 glTF 相对图片，请改用 v2 资源包"
                    ).into()),
                }
                };
                match super::v2::decode_standard(name, material, &mut load) {
                    Ok(tile) => {
                        tiles.push(tile);
                        tiles.len() - 1
                    }
                    Err(err) => {
                        log::warn!("{}", err.reason);
                        0
                    }
                }
            } else {
                candidates
                    .into_iter()
                    .rev()
                    .find_map(|key| {
                        *cache.entry(key.clone()).or_insert_with(|| {
                            let pack = &packs[key.0];
                            match pack.decode(&key.1) {
                                Ok(tile) => {
                                    tiles.push(tile);
                                    Some(tiles.len() - 1)
                                }
                                Err(err) => {
                                    log::warn!("{} / {}: {err}", pack.root.display(), key.1);
                                    None
                                }
                            }
                        })
                    })
                    .unwrap_or(0)
            };
            if layer > 0 {
                bound_faces += 1;
            } else if had_binding || standard.is_some() {
                failed_decodes += 1;
            } else {
                missing_bindings += 1;
            }
            use crate::world::block;
            let block_name = blocks.get(slot / 6).copied();
            let block_id = block_name.and_then(block::id_named);
            let layer = match (layer, block_id) {
                (0, Some(id)) if block::accepts_opacity(id) => {
                    *defaults.entry(id).or_insert_with(|| {
                        tiles.push(Tile::transparent_fallback(id));
                        tiles.len() - 1
                    })
                }
                (0, None) if slot >= blocks.len() * 6 && standard.is_none() => {
                    if let Some(tile) = Tile::mesh_fallback(&custom[slot - blocks.len() * 6].name) {
                        tiles.push(tile);
                        tiles.len() - 1
                    } else {
                        0
                    }
                }
                _ => layer,
            };
            let tile = &tiles[layer];
            height_faces += usize::from(tile.has_height);
            normal_ao_faces += usize::from(tile.has_normal_ao);
            let fallback = fallback_color(block_name.unwrap_or("stone"), slot % 6);
            faces.push(FaceBinding {
                glass: block_id.is_some_and(block::is_glass) as u32,
                fallback,
                layer: layer as u32,
                resolution: tile.color.width(),
                height: tile.has_height as u32,
                normal_ao: tile.has_normal_ao as u32,
            });
        }

        let total_faces = faces.len();
        let size = tiles.iter().map(|t| t.color.width()).max().unwrap();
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
        log::info!(
            "材质绑定: {}/{} 面已绑定，{} 面回退（无绑定 {}, 解码失败 {}），{} 层 × {}px，高度面 {}，法线/AO 面 {}",
            report.bound_faces,
            report.total_faces,
            report.fallback_faces,
            report.missing_bindings,
            report.failed_decodes,
            report.layers,
            report.tile_size,
            report.height_faces,
            report.normal_ao_faces
        );
        let mut result = Self {
            colors: vec![],
            normals: vec![],
            surfaces: vec![],
            emissives: vec![],
            faces,
            report,
        };
        for t in tiles {
            result.colors.push(fit(t.color));
            result.normals.push(fit(t.normal));
            result.surfaces.push(fit(t.surface));
            result.emissives.push(fit(t.emissive));
        }
        result
    }
}

// Pack linear RGB for WGSL unpack4x8unorm without allocating texture array layers.
pub(super) fn fallback_color(name: &str, face: usize) -> u32 {
    use crate::world::block;
    let id = block::id_named(name).unwrap_or(block::STONE);
    let rgb = if id == block::DRY_GRASS && FACE_NAMES[face] != "top" {
        [142, 129, 80]
    } else {
        block::INFO[id as usize].color
    };
    let [r, g, b] =
        rgb.map(|channel| (super::mipmap::srgb_to_linear(channel) * 255.0).round() as u8);
    u32::from_le_bytes([r, g, b, 255])
}

/// The one resource-pack selection rule shared by model installation and material loading:
/// `base.sqlite`, `local.sqlite`, `materials.sqlite`, then the rest by file name; an explicit
/// pack (`MC_RESOURCE_PACK`) is applied last and never loaded twice.
pub(crate) fn discover_packs(
    assets_root: &Path,
    extra: Option<&Path>,
) -> std::io::Result<Vec<PathBuf>> {
    log::info!("材质资源根目录: {}", assets_root.display());
    let directory = assets_root.join("pbr");
    let mut roots = Vec::new();
    if directory.is_dir() {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("sqlite") {
                roots.push(path);
            }
        }
        roots.sort_by_cached_key(|p| {
            let priority = match p.file_name().and_then(|s| s.to_str()) {
                Some("base.sqlite") => 0,
                Some("local.sqlite") => 1,
                Some("materials.sqlite") => 2,
                _ => 3,
            };
            (priority, p.clone())
        });
    }
    if let Some(root) = extra {
        let explicit = root.canonicalize().ok();
        roots.retain(|path| {
            path != root
                && !explicit
                    .as_ref()
                    .is_some_and(|p| path.canonicalize().is_ok_and(|resolved| resolved == *p))
        });
        roots.push(root.to_path_buf());
    }
    Ok(roots)
}

#[cfg(test)]
mod tests;
