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
        for candidates in slots {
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
            faces.push(FaceBinding {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block;

    fn block_names() -> Vec<&'static str> {
        block::names().collect()
    }

    #[test]
    fn overlay_resolves_export_ids_per_face_without_changing_other_blocks() {
        use serde_json::json;
        let path = std::env::temp_dir().join(format!(
            "mc-pack-{}-{}",
            std::process::id(),
            getrandom::u32().unwrap()
        ));
        std::fs::create_dir(&path).unwrap();
        let mut faces = HashMap::new();
        let mut sets = Vec::new();
        let mut exports = Vec::new();
        for (i, face) in ["top", "bottom", "front", "back", "left", "right"]
            .iter()
            .enumerate()
        {
            let key = format!("export-{i}");
            let material = format!("mat-{i}");
            faces.insert(*face, (key.clone(), material.clone()));
            sets.push(json!({ "name":material, "resolution":16, "channel_data":{
                "color":{"state":"constant","value":[i,2,3]}, "opacity":{"state":"default","value":255},
                "height":{"state":"texture"}, "ao":{"state":"default","value":255},
                "normal_xy":{"state":"default","value":[128,128]}, "smoothness":{"state":"default","value":75},
                "metallic":{"state":"default","value":0}, "f0":{"state":"default","value":10},
                "emissive":{"state":"default","value":0}
            }}));
            exports.push(json!({"file":key, "files":{"normal":"height.png"}}));
        }
        let bindings: HashMap<_, _> = faces.iter().map(|(f, (k, _))| (f, k)).collect();
        let names: HashMap<_, _> = faces.iter().map(|(f, (_, n))| (f, n)).collect();
        let blocks = json!({"format_version":2, "blocks":[{"id":"grass","name":"Display name","faces":names, "face_exports":bindings}]});
        let manifest = json!({"format_version":2, "texture_sets":sets, "exports":exports});
        std::fs::write(path.join("manifest.json"), manifest.to_string()).unwrap();
        std::fs::write(path.join("blocks.json"), blocks.to_string()).unwrap();
        RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 45]))
            .save(path.join("height.png"))
            .unwrap();
        let library = MaterialLibrary::from_roots(&block_names(), vec![path.clone()]);
        std::fs::remove_dir_all(path).unwrap();
        let binding = |block, face: usize| library.faces[block as usize * 6 + face];
        for (face, number) in [5, 4, 0, 1, 2, 3].into_iter().enumerate() {
            let m = binding(block::GRASS, face);
            assert_eq!(
                library.colors[m.layer as usize][(0, 0)].0,
                [number, 2, 3, 255]
            );
            assert_eq!(
                library.normals[m.layer as usize][(0, 0)].0,
                [128, 128, 255, 45]
            );
            assert_eq!((m.height, m.normal_ao, m.resolution), (1, 0, 16));
        }
        assert_ne!(
            binding(block::DIRT, 3).layer,
            binding(block::GRASS, 3).layer
        );
        assert_eq!(binding(block::DIRT, 3).height, 0);
        assert_eq!(
            binding(block::STONE, 0).layer,
            binding(block::STONE, 5).layer
        );
    }

    #[test]
    fn clean_checkout_needs_no_material_pack() {
        let library = MaterialLibrary::from_roots(&block_names(), Vec::new());
        assert_eq!(library.faces.len(), block::INFO.len() * 6);
        assert!(
            library
                .faces
                .iter()
                .all(|face| face.layer == 0 && face.height == 0)
        );
        assert_eq!(library.colors[0][(0, 0)].0, [128, 128, 128, 255]);
    }

    fn temp_pack(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mc-{label}-{}-{}",
            std::process::id(),
            getrandom::u32().unwrap()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn constant_pack_json(color: [u8; 3], faces: &[&str]) -> (String, String) {
        let mut face_names = HashMap::new();
        let mut face_exports = HashMap::new();
        for face in faces {
            face_names.insert((*face).to_string(), "mat".to_string());
            face_exports.insert((*face).to_string(), Some("exp".to_string()));
        }
        let blocks = serde_json::json!({
            "format_version": 2,
            "blocks": [{ "id": "grass", "faces": face_names, "face_exports": face_exports }]
        });
        let manifest = serde_json::json!({
            "format_version": 2,
            "texture_sets": [{
                "name": "mat",
                "resolution": 16,
                "channel_data": {
                    "color": {"state": "constant", "value": color},
                    "opacity": {"state": "default", "value": 255},
                    "height": {"state": "default", "value": 128},
                    "ao": {"state": "default", "value": 255},
                    "normal_xy": {"state": "default", "value": [128, 128]},
                    "smoothness": {"state": "default", "value": 75},
                    "metallic": {"state": "default", "value": 0},
                    "f0": {"state": "default", "value": 10},
                    "emissive": {"state": "default", "value": 0}
                }
            }],
            "exports": [{"file": "exp", "files": {}}]
        });
        (blocks.to_string(), manifest.to_string())
    }

    #[test]
    fn missing_material_pack_reports_all_faces_as_unbound() {
        let library = MaterialLibrary::from_roots(&block_names(), Vec::new());
        let report = library.report();
        assert_eq!(report.total_faces, block::INFO.len() * 6);
        assert_eq!(report.bound_faces, 0);
        assert_eq!(report.fallback_faces, report.total_faces);
        assert_eq!(report.missing_bindings, report.total_faces);
        assert_eq!((report.failed_decodes, report.layers, report.tile_size), (0, 1, 1));
        assert!(report.packs.is_empty());
    }

    #[test]
    fn broken_manifest_and_missing_texture_are_reported_without_aborting_other_packs() {
        let root = temp_pack("material-report");
        let bad = root.join("bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("blocks.json"), "{").unwrap();
        std::fs::write(bad.join("manifest.json"), "{}").unwrap();

        let broken = root.join("broken");
        std::fs::create_dir(&broken).unwrap();
        let (blocks, mut manifest): (String, String) =
            constant_pack_json([200, 10, 20], &["top"]);
        manifest = manifest.replace(r#""state":"constant","value":[200,10,20]"#, r#""state":"texture""#);
        std::fs::write(broken.join("blocks.json"), blocks).unwrap();
        std::fs::write(broken.join("manifest.json"), manifest).unwrap();

        let valid = root.join("valid");
        std::fs::create_dir(&valid).unwrap();
        let (blocks, manifest) = constant_pack_json([1, 2, 3], &["top"]);
        std::fs::write(valid.join("blocks.json"), blocks).unwrap();
        std::fs::write(valid.join("manifest.json"), manifest).unwrap();

        let library =
            MaterialLibrary::from_roots(&block_names(), vec![bad, broken, valid.clone()]);
        std::fs::remove_dir_all(&root).unwrap();

        let report = library.report();
        assert_eq!(report.packs.len(), 3);
        assert!(matches!(report.packs[0].status, PackStatus::Skipped(_)));
        assert_eq!(report.packs[2].root, valid);
        assert_eq!(report.packs[2].bound_faces, 1);
        assert_eq!(report.layers, 2);

        assert_eq!(report.bound_faces, 1, "broken pack 不应遮住较低优先级的有效包");
        assert_eq!(report.failed_decodes, 0);
        assert_eq!(report.fallback_faces, report.total_faces - 1);
        let top = library.faces[block::GRASS as usize * 6 + 2];
        assert_eq!(library.colors[top.layer as usize][(0, 0)].0, [1, 2, 3, 255]);

        // 删除有效包后，只有坏贴图的包会以「解码失败」回退，而不是算成没有绑定。
        let root = temp_pack("material-fallback");
        let (blocks, manifest): (String, String) =
            constant_pack_json([200, 10, 20], &["top"]);
        let manifest =
            manifest.replace(r#""state":"constant","value":[200,10,20]"#, r#""state":"texture""#);
        std::fs::write(root.join("blocks.json"), blocks).unwrap();
        std::fs::write(root.join("manifest.json"), manifest).unwrap();
        let library = MaterialLibrary::from_roots(&block_names(), vec![root.clone()]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(library.report().failed_decodes, 1);
        assert_eq!(library.report().bound_faces, 0);
        assert_eq!(library.faces[block::GRASS as usize * 6 + 2].layer, 0);
    }

    #[test]
    fn discovery_and_explicit_pack_bind_faces_identically_and_overlay_order_is_preserved() {
        let root = temp_pack("material-layout");
        let assets = root.join("assets");
        let exports = assets.join("pbr").join("exports");
        std::fs::create_dir_all(&exports).unwrap();
        let (blocks, manifest) = constant_pack_json([9, 20, 30], &["top", "front"]);
        std::fs::write(exports.join("blocks.json"), blocks).unwrap();
        std::fs::write(exports.join("manifest.json"), manifest).unwrap();

        let discovered = MaterialLibrary::load(&block_names(), &assets, None).unwrap();
        let empty_assets = root.join("empty");
        std::fs::create_dir_all(empty_assets.join("pbr")).unwrap();
        let explicit =
            MaterialLibrary::load(&block_names(), &empty_assets, Some(&exports)).unwrap();
        assert_eq!(discovered.faces, explicit.faces);
        assert_eq!(discovered.colors, explicit.colors);
        assert_eq!(discovered.normals, explicit.normals);
        assert_eq!(discovered.surfaces, explicit.surfaces);
        assert_eq!(discovered.report().bound_faces, 2);
        assert_eq!(explicit.report().bound_faces, 2);
        let discovered_report = discovered.report();
        assert_eq!(discovered_report.loaded_packs().count(), 1);
        assert_eq!(discovered_report.loaded_packs().next().unwrap().root, exports);

        let overlay = root.join("overlay");
        std::fs::create_dir_all(&overlay).unwrap();
        let (blocks, manifest) = constant_pack_json([90, 80, 70], &["front"]);
        std::fs::write(overlay.join("blocks.json"), blocks).unwrap();
        std::fs::write(overlay.join("manifest.json"), manifest).unwrap();
        let mixed = MaterialLibrary::load(&block_names(), &assets, Some(&overlay)).unwrap();
        // 显式覆盖包最后加载，只覆盖它声明的面。
        let layered = MaterialLibrary::from_roots(&block_names(), vec![exports.clone(), overlay]);
        assert_eq!(mixed.faces, layered.faces);
        let top = layered.faces[block::GRASS as usize * 6 + 2];
        let front = layered.faces[block::GRASS as usize * 6 + 4];
        assert_eq!(layered.colors[top.layer as usize][(0, 0)].0, [9, 20, 30, 255]);
        assert_eq!(layered.colors[front.layer as usize][(0, 0)].0, [90, 80, 70, 255]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn constant_packed_channels_do_not_need_files() {
        let material: Material = serde_json::from_value(serde_json::json!({
            "name":"test", "resolution":32, "channel_data":{
                "color":{"state":"constant","value":[1,2,3]}, "opacity":{"state":"constant","value":193},
                "height":{"state":"constant","value":255}, "ao":{"state":"constant","value":0},
                "normal_xy":{"state":"constant","value":[97,174]}, "smoothness":{"state":"constant","value":153},
                "metallic":{"state":"constant","value":255}, "f0":{"state":"default","value":10},
                "emissive":{"state":"constant","value":127}
            }
        })).unwrap();
        let export = Export {
            file: "test".into(),
            files: HashMap::new(),
        };
        let tile = Tile::decode(Path::new("unused"), &export, &material).unwrap();
        assert_eq!(tile.color[(1, 1)].0, [1, 2, 3, 193]);
        assert_eq!(tile.normal[(1, 1)].0, [97, 174, 0, 255]);
        assert_eq!(tile.surface[(1, 1)].0, [153, 10, 255, 127]);
        assert!(tile.has_height && tile.has_normal_ao);
    }
}
