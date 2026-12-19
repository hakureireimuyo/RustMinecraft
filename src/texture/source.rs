//! Read the v2 block/face bindings first, then decode only the packed images they use.
//!
//! The loader receives the block-name table from the caller instead of importing the
//! world module: 材质层只负责"名字 → 槽位"的映射，方块定义归世界层。

use super::{FaceBinding, MaterialLibrary, MaterialReport, PackReport, PackStatus};
use image::{Rgba, RgbaImage, imageops};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FACE_NAMES: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];

#[derive(Deserialize)]
struct Blocks {
    format_version: u32,
    blocks: Vec<Block>,
}
#[derive(Deserialize)]
struct Block {
    // Blender v2 originally used name as its stable key, before a separate display name.
    id: Option<String>,
    #[serde(default)]
    name: String,
    faces: HashMap<String, Option<String>>,
    face_exports: HashMap<String, Option<String>>,
}
#[derive(Deserialize)]
struct Manifest {
    format_version: u32,
    texture_sets: Vec<Material>,
    exports: Vec<Export>,
}
#[derive(Deserialize)]
struct Export {
    file: String,
    files: HashMap<String, PathBuf>,
}
#[derive(Deserialize)]
struct Material {
    name: String,
    resolution: u32,
    channel_data: Channels,
}
#[derive(Deserialize)]
struct Channels {
    color: Channel<[u8; 3]>,
    opacity: Channel<u8>,
    normal_xy: Channel<[u8; 2]>,
    ao: Channel<u8>,
    height: Channel<u8>,
    smoothness: Channel<u8>,
    metallic: Channel<u8>,
    f0: Channel<u8>,
    emissive: Channel<u8>,
}
#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum Channel<T> {
    Texture,
    #[serde(alias = "default")]
    Constant {
        value: T,
    },
}
impl<T: Copy + PartialEq> Channel<T> {
    fn textured(&self) -> bool {
        matches!(self, Self::Texture)
    }
    fn value(&self, sample: T) -> T {
        match self {
            Self::Texture => sample,
            Self::Constant { value } => *value,
        }
    }
    fn differs(&self, neutral: T) -> bool {
        self.textured() || self.value(neutral) != neutral
    }
}

struct Tile {
    color: RgbaImage,
    normal: RgbaImage,
    surface: RgbaImage,
    has_height: bool,
    has_normal_ao: bool,
}

impl Tile {
    fn missing() -> Self {
        let pixel = |rgba| RgbaImage::from_pixel(1, 1, Rgba(rgba));
        Self {
            color: pixel([128, 128, 128, 255]),
            normal: pixel([128, 128, 255, 128]),
            surface: pixel([75, 10, 0, 0]),
            has_height: false,
            has_normal_ao: false,
        }
    }
    fn decode(root: &Path, export: &Export, material: &Material) -> Result<Self> {
        let n = material.resolution;
        if !matches!(n, 16 | 32 | 64 | 128) {
            return Err(format!("unsupported tile resolution: {n}").into());
        }
        let c = &material.channel_data;
        let read = |key: &str, needed: bool| -> Result<RgbaImage> {
            if !needed {
                return Ok(RgbaImage::new(n, n));
            }
            let rel = export
                .files
                .get(key)
                .ok_or_else(|| format!("{}: missing {key}", export.file))?;
            if rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            {
                return Err(format!("invalid pack path: {}", rel.display()).into());
            }
            let path = root.join(rel);
            let img = image::open(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .to_rgba8();
            if img.dimensions() != (n, n) {
                return Err(format!("{}: expected {n}x{n}", path.display()).into());
            }
            Ok(img)
        };
        let mut color = read("color", c.color.textured() || c.opacity.textured())?;
        let mut normal = read(
            "normal",
            c.normal_xy.textured() || c.ao.textured() || c.height.textured(),
        )?;
        let mut surface = read(
            "pbr",
            c.smoothness.textured()
                || c.metallic.textured()
                || c.f0.textured()
                || c.emissive.textured(),
        )?;
        for p in color.pixels_mut() {
            let [r, g, b] = c.color.value([p[0], p[1], p[2]]);
            *p = Rgba([r, g, b, c.opacity.value(p[3])]);
        }
        for p in normal.pixels_mut() {
            let [x, y] = c.normal_xy.value([p[0], p[1]]);
            *p = Rgba([x, y, c.ao.value(p[2]), c.height.value(p[3])]);
        }
        for p in surface.pixels_mut() {
            let metal = c.metallic.value(if p[1] == 255 { 255 } else { 0 }) == 255;
            // Separate the categorical metal flag before filtering or building mipmaps.
            let dielectric = if metal { 10 } else { c.f0.value(p[1]) };
            *p = Rgba([
                c.smoothness.value(p[0]),
                dielectric,
                if metal { 255 } else { 0 },
                c.emissive.value(p[3]),
            ]);
        }
        Ok(Self {
            color,
            normal,
            surface,
            has_height: c.height.differs(128),
            has_normal_ao: c.normal_xy.differs([128, 128]) || c.ao.differs(255),
        })
    }
}

struct Pack {
    root: PathBuf,
    blocks: Vec<Block>,
    materials: HashMap<String, Material>,
    exports: HashMap<String, Export>,
}
impl Pack {
    fn decode(&self, export: &str, material: &str) -> Result<Tile> {
        let export = self
            .exports
            .get(export)
            .ok_or_else(|| format!("missing export {export}"))?;
        let material = self
            .materials
            .get(material)
            .ok_or_else(|| format!("missing material {material}"))?;
        Tile::decode(&self.root, export, material)
    }

    fn open(root: PathBuf) -> Result<Self> {
        let blocks: Blocks = serde_json::from_slice(&std::fs::read(root.join("blocks.json"))?)?;
        let manifest: Manifest =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json"))?)?;
        if (blocks.format_version, manifest.format_version) != (2, 2) {
            return Err("expected MC PBR v2".into());
        }
        Ok(Self {
            root,
            blocks: blocks.blocks,
            materials: manifest
                .texture_sets
                .into_iter()
                .map(|m| (m.name.clone(), m))
                .collect(),
            exports: manifest
                .exports
                .into_iter()
                .map(|e| (e.file.clone(), e))
                .collect(),
        })
    }
}

impl MaterialLibrary {
    /// `blocks` 是按方块 ID 排序的名字表；`extra` 是最高优先级的额外材质包。
    pub fn load(
        blocks: &[&'static str],
        assets_root: &Path,
        extra: Option<&Path>,
    ) -> Result<Self> {
        log::info!("材质资源根目录: {}", assets_root.display());
        let directory = assets_root.join("pbr");
        let mut roots = Vec::new();
        if directory.is_dir() {
            for entry in std::fs::read_dir(directory)? {
                let path = entry?.path();
                if path.join("blocks.json").is_file() {
                    roots.push(path);
                }
            }
            // Preserve the existing dev overlay order; arbitrary pack directories follow by name.
            roots.sort_by_cached_key(|p| {
                let priority = match p.file_name().and_then(|s| s.to_str()) {
                    Some("base") => 0,
                    Some("local") => 1,
                    Some("exports") => 2,
                    _ => 3,
                };
                (priority, p.clone())
            });
        }
        if let Some(root) = extra {
            // 显式指定默认包时仅加载一次，并保留最高优先级。
            roots.retain(|path| path != root);
            roots.push(root.to_path_buf());
        }
        Ok(Self::from_roots(blocks, roots))
    }

    pub(super) fn from_roots(blocks: &[&'static str], roots: Vec<PathBuf>) -> Self {
        // First resolve overrides; a replaced material is never opened or uploaded.
        let mut packs = Vec::new();
        let mut reports = Vec::new();
        let mut slots = vec![Vec::new(); blocks.len() * 6];
        for root in roots {
            let pack = match Pack::open(root.clone()) {
                Ok(pack) => pack,
                Err(err) => {
                    log::warn!("Skipping material pack {}: {err}", root.display());
                    reports.push(PackReport {
                        root,
                        status: PackStatus::Skipped(err.to_string()),
                        bound_faces: 0,
                    });
                    continue;
                }
            };
            let mut pack_bound_faces = 0usize;
            for b in &pack.blocks {
                let key = b.id.as_deref().unwrap_or(&b.name);
                let Some(id) = blocks.iter().position(|name| *name == key) else {
                    continue;
                };
                for (face, name) in FACE_NAMES.iter().enumerate() {
                    let Some(binding) = b.face_exports.get(*name) else {
                        continue;
                    };
                    let slot = &mut slots[id as usize * 6 + face];
                    match binding {
                        None => slot.clear(),
                        Some(export) => {
                            if let Some(Some(material)) = b.faces.get(*name) {
                                slot.push((packs.len(), export.clone(), material.clone()));
                                pack_bound_faces += 1;
                            } else {
                                log::warn!("{}.{}: no material name", key, name);
                            }
                        }
                    }
                }
            }
            log::info!(
                "材质包已加载: {} ({} 个方块声明, {} 个面绑定)",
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
        let mut cache = HashMap::new();
        let mut faces = Vec::new();
        let mut missing_bindings = 0usize;
        let mut failed_decodes = 0usize;
        let mut bound_faces = 0usize;
        let mut height_faces = 0usize;
        let mut normal_ao_faces = 0usize;
        for (slot, candidates) in slots.into_iter().enumerate() {
            let had_binding = !candidates.is_empty();
            // Try the highest-priority binding first; keep a lower layer if an optional PNG is broken.
            let layer = candidates
                .into_iter()
                .rev()
                .find_map(|key| {
                    *cache.entry(key.clone()).or_insert_with(|| {
                        let pack = &packs[key.0];
                        match pack.decode(&key.1, &key.2) {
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
                .unwrap_or(0);
            if layer > 0 {
                bound_faces += 1;
            } else if had_binding {
                failed_decodes += 1;
            } else {
                missing_bindings += 1;
            }
            let tile = &tiles[layer];
            height_faces += usize::from(tile.has_height);
            normal_ao_faces += usize::from(tile.has_normal_ao);
            let fallback = fallback_color(blocks[slot / 6], slot % 6);
            faces.push(FaceBinding {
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
            faces,
            report,
        };
        for t in tiles {
            result.colors.push(fit(t.color));
            result.normals.push(fit(t.normal));
            result.surfaces.push(fit(t.surface));
        }
        result
    }
}

// Pack linear RGB for WGSL unpack4x8unorm without allocating texture array layers.
fn fallback_color(name: &str, face: usize) -> u32 {
    use crate::world::block;
    let id = block::id_named(name).unwrap_or(block::STONE);
    let rgb = if id == block::DRY_GRASS && FACE_NAMES[face] != "top" {
        [142, 129, 80]
    } else {
        block::info(id).color
    };
    let [r, g, b] = rgb.map(|channel| {
        (super::mipmap::srgb_to_linear(channel) * 255.0).round() as u8
    });
    u32::from_le_bytes([r, g, b, 255])
}

#[cfg(test)]
mod tests;
