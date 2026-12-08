//! Resolve numeric material IDs through built-in and external resource maps.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use image::{RgbaImage, imageops};
use crate::world::block;

const BUILTIN_ROOT: &str = "assets/textures";
const BUILTIN_MAP: &str = include_str!("../../assets/textures/materials.json");
const RESOURCE_MAP_FILE: &str = "materials.json";
const TARGET_TILE_SIZE: u32 = 64;

type MaterialMap = BTreeMap<u8, String>;

/// Read all texture-array layers in material-ID order.
///
/// `MC_RESOURCE_PACK` may point to a directory with a `materials.json` file.
/// Entries in that map override built-in paths for the same numeric IDs.
pub fn load_tiles() -> Vec<RgbaImage> {
    let builtin = parse_map(BUILTIN_MAP).expect("built-in material map is invalid");
    let mut overrides = MaterialMap::new();
    let mut override_root = None;

    if let Some(path) = std::env::var_os("MC_RESOURCE_PACK") {
        let root = PathBuf::from(path);
        match std::fs::read_to_string(root.join(RESOURCE_MAP_FILE)) {
            Ok(contents) => match parse_map(&contents) {
                Ok(map) => {
                    log::info!(
                        "读取外置资源包映射：{}（{} 个材质）",
                        root.display(),
                        map.len()
                    );
                    overrides = map;
                    override_root = Some(root);
                }
                Err(err) => log::warn!("外置资源包映射无效，使用内置映射：{err}"),
            },
            Err(err) => log::warn!(
                "无法读取外置资源包映射 {}：{err}；使用内置映射",
                root.join(RESOURCE_MAP_FILE).display()
            ),
        }
    }

    let max_id = builtin
        .keys()
        .chain(overrides.keys())
        .copied()
        .max()
        .unwrap_or(0);
    let builtin_root = Path::new(BUILTIN_ROOT);
    let mut tiles = Vec::with_capacity(max_id as usize + 1);

    for id in 0..=max_id {
        let loaded_override = overrides.get(&id).and_then(|path| {
            let root = override_root.as_deref()?;
            match load_image(root, path) {
                Ok(image) => Some(image),
                Err(err) => {
                    log::warn!("材质 {id} 的外置贴图 {path} 加载失败：{err}；尝试本地贴图");
                    None
                }
            }
        });
        let image = loaded_override.or_else(|| {
            builtin
                .get(&id)
                .and_then(|path| match load_image(builtin_root, path) {
                    Ok(image) => Some(image),
                    Err(image::ImageError::IoError(err)) if err.kind() == std::io::ErrorKind::NotFound => None,
                    Err(err) => {
                        log::warn!("材质 {id} 的本地贴图 {path} 加载失败：{err}");
                        None
                    }
                })
        });
        tiles.push(image.unwrap_or_else(|| {
            log::debug!("材质 {id} 没有可用贴图，使用内置纯色");
            solid_tile(id)
        }));
    }

    log::info!(
        "材质映射完成：{} 个编号，贴图尺寸 {}px",
        tiles.len(),
        TARGET_TILE_SIZE
    );
    tiles
}

fn parse_map(contents: &str) -> Result<MaterialMap, String> {
    let document: serde_json::Value =
        serde_json::from_str(contents).map_err(|err| format!("JSON 解析失败：{err}"))?;
    let entries = document
        .get("materials")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "必须包含 materials 对象".to_owned())?;
    let mut materials = MaterialMap::new();

    for (key, value) in entries {
        let id = key
            .parse::<u8>()
            .map_err(|_| format!("材质编号必须是 0..255：{key}"))?;
        let path = value
            .as_str()
            .ok_or_else(|| format!("材质 {id} 的路径必须是字符串"))?;
        let path = Path::new(path);
        if path.as_os_str().is_empty()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(format!("材质 {id} 的路径必须是非空相对路径"));
        }
        materials.insert(id, path.to_string_lossy().into_owned());
    }

    if materials.is_empty() {
        return Err("materials 对象不能为空".to_owned());
    }
    Ok(materials)
}

fn load_image(root: &Path, relative_path: &str) -> image::ImageResult<RgbaImage> {
    let path = root.join(relative_path);
    let image = image::open(path)?.to_rgba8();
    Ok(imageops::resize(
        &image,
        TARGET_TILE_SIZE,
        TARGET_TILE_SIZE,
        imageops::FilterType::Triangle,
    ))
}

fn solid_tile(id: u8) -> RgbaImage {
    let [r, g, b] = match id {
        block::MATERIAL_STONE => [131, 135, 140],
        block::MATERIAL_DIRT => [128, 85, 58],
        block::MATERIAL_GRASS_TOP => [131, 175, 82],
        block::MATERIAL_GRASS_SIDE => [126, 139, 75],
        block::MATERIAL_JUNGLE_LOG => [102, 75, 51],
        block::MATERIAL_JUNGLE_LOG_TOP => [180, 145, 96],
        block::MATERIAL_OAK_LEAVES => [70, 123, 66],
        block::MATERIAL_GLASS => [174, 213, 225],
        _ => [160, 160, 160],
    };
    RgbaImage::from_pixel(TARGET_TILE_SIZE, TARGET_TILE_SIZE, image::Rgba([r, g, b, 255]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_preset_materials_have_distinct_uniform_fallbacks() {
        let mut colors = std::collections::BTreeSet::new();
        for id in parse_map(BUILTIN_MAP).unwrap().into_keys() {
            let tile = solid_tile(id);
            assert_eq!(tile.dimensions(), (TARGET_TILE_SIZE, TARGET_TILE_SIZE));
            let color = tile.get_pixel(0, 0);
            assert!(tile.pixels().all(|pixel| pixel == color));
            assert_ne!(color, solid_tile(255).get_pixel(0, 0));
            assert!(colors.insert(color.0));
        }
    }

    #[test]
    fn external_map_overrides_only_matching_material_ids() {
        let builtin = parse_map(r#"{"materials":{"0":"stone.png","1":"dirt.png"}}"#).unwrap();
        let external =
            parse_map(r#"{"materials":{"1":"custom/dirt.png","7":"glass.png"}}"#).unwrap();
        let merged = builtin.into_iter().chain(external).collect::<MaterialMap>();

        assert_eq!(merged.get(&0).map(String::as_str), Some("stone.png"));
        assert_eq!(merged.get(&1).map(String::as_str), Some("custom/dirt.png"));
        assert_eq!(merged.get(&7).map(String::as_str), Some("glass.png"));
    }

    #[test]
    fn material_paths_cannot_escape_the_pack_directory() {
        assert!(parse_map(r#"{"materials":{"0":"../outside.png"}}"#).is_err());
        assert!(parse_map(r#"{"materials":{"0":"textures/stone.png"}}"#).is_ok());
    }
}
