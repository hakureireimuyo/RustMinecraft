//! Resolve numeric material IDs through built-in and external resource maps.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use image::{RgbaImage, imageops};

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
                    log::warn!("材质 {id} 的外置贴图加载失败：{err}；尝试内置贴图");
                    None
                }
            }
        });
        let image = loaded_override.or_else(|| {
            builtin
                .get(&id)
                .and_then(|path| match load_image(builtin_root, path) {
                    Ok(image) => Some(image),
                    Err(err) => {
                        log::error!("材质 {id} 的内置贴图加载失败：{err}");
                        None
                    }
                })
        });
        tiles.push(image.unwrap_or_else(|| {
            log::warn!("材质 {id} 没有可用贴图，使用占位贴图");
            placeholder(id)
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

fn load_image(root: &Path, relative_path: &str) -> Result<RgbaImage, String> {
    let path = root.join(relative_path);
    let image = image::open(&path)
        .map_err(|err| format!("{}：{err}", path.display()))?
        .to_rgba8();
    Ok(imageops::resize(
        &image,
        TARGET_TILE_SIZE,
        TARGET_TILE_SIZE,
        imageops::FilterType::Triangle,
    ))
}

fn placeholder(id: u8) -> RgbaImage {
    let colors = [[255, 0, 255, 255], [40, 20, 40, 255]];
    let mut image = RgbaImage::new(TARGET_TILE_SIZE, TARGET_TILE_SIZE);
    for y in 0..TARGET_TILE_SIZE {
        for x in 0..TARGET_TILE_SIZE {
            let checker = ((x / 8) + (y / 8) + u32::from(id)) % 2;
            image.put_pixel(x, y, image::Rgba(colors[checker as usize]));
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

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
