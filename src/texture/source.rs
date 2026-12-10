//! Resolve numeric material IDs through built-in and external resource maps.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use image::{RgbaImage, imageops};
use crate::world::block;

const BUILTIN_ROOT: &str = "assets/textures";
const BUILTIN_MAP: &str = include_str!("../../assets/textures/materials.json");
const RESOURCE_MAP_FILE: &str = "materials.json";

/// 运行时统一的方块贴图边长（像素）。
///
/// 按 16×16 像素风定：源图小于它时用**最近邻**放大，色块边缘保持锐利；
/// 源图大于它时用 **Lanczos3** 缩小，避免大面积降采样的走样。
const TARGET_TILE_SIZE: u32 = 16;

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
    let image = image::open(root.join(relative_path))?.to_rgba8();
    Ok(fit_to_tile(image))
}

/// 把任意尺寸的源图变成一块 [`TARGET_TILE_SIZE`] 见方的贴图。
///
/// 放大用最近邻：像素风放大要变成整齐色块，不能被插值糊掉。
/// 缩小用 Lanczos3：`image` 的缩放支持核会随缩放比例扩大，几十倍降采样也只按
/// 目标像素数计费，比逐级减半更快，也不像双线性那样走样。
fn fit_to_tile(image: RgbaImage) -> RgbaImage {
    let (width, height) = image.dimensions();
    let filter = if width <= TARGET_TILE_SIZE && height <= TARGET_TILE_SIZE {
        imageops::FilterType::Nearest
    } else {
        imageops::FilterType::Lanczos3
    };
    imageops::resize(&image, TARGET_TILE_SIZE, TARGET_TILE_SIZE, filter)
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
        block::MATERIAL_SAND => [219, 207, 163],
        block::MATERIAL_SANDSTONE => [213, 200, 154],
        block::MATERIAL_GRAVEL => [128, 126, 124],
        block::MATERIAL_CLAY => [164, 168, 184],
        block::MATERIAL_SNOW => [240, 245, 245],
        block::MATERIAL_ICE => [168, 200, 232],
        block::MATERIAL_ANDESITE => [138, 141, 143],
        block::MATERIAL_GRANITE => [154, 117, 99],
        block::MATERIAL_BEDROCK => [86, 86, 86],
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

    /// 内置清单必须覆盖所有给方块面用的材质编号，否则纹理数组会缺层。
    ///
    /// 这里只查清单与常量的对应关系，不去读盘：贴图是否存在取决于使用者的资源目录，
    /// 端到端加载由运行程序验证。
    #[test]
    fn declared_map_covers_every_block_material() {
        let declared = parse_map(BUILTIN_MAP).unwrap();
        for id in 0..=block::MATERIAL_BEDROCK {
            assert!(
                declared.contains_key(&id),
                "材质 {id} 没有在 materials.json 里声明"
            );
        }
    }

    /// 像素风放大要保持色块锐利，大图缩小要被加权平均而不是直接抽点。
    #[test]
    fn upscale_keeps_hard_edges_and_downscale_blends() {
        let mut small = RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
        small.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
        let upscaled = fit_to_tile(small);
        assert_eq!(upscaled.dimensions(), (TARGET_TILE_SIZE, TARGET_TILE_SIZE));
        assert!(
            upscaled
                .pixels()
                .all(|pixel| { pixel.0 == [0, 0, 0, 255] || pixel.0 == [255, 255, 255, 255] }),
            "最近邻放大不应该产生中间色"
        );

        let mut large = RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 0, 255]));
        large.put_pixel(32, 32, image::Rgba([255, 255, 255, 255]));
        let downscaled = fit_to_tile(large);
        assert_eq!(
            downscaled.dimensions(),
            (TARGET_TILE_SIZE, TARGET_TILE_SIZE)
        );
        assert!(
            downscaled
                .pixels()
                .any(|pixel| pixel.0[0] > 0 && pixel.0[0] < 255),
            "Lanczos3 缩小应该把单点亮度摊到邻居上"
        );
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
