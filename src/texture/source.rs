//! 素材层：把「磁盘上的图」变成「一组统一尺寸的方块贴图」。
//!
//! 这一层**完全不碰 GPU**，只处理像素，所以可以单测、可以离线跑。
//!
//! 三种来源，按优先级：
//! 1. `assets/textures/atlas.png` —— 一张合图，按格子切开
//! 2. `assets/textures/*.png` 四张分图 —— 分别缩放后作为独立贴图
//! 3. 都没有 —— 程序生成占位贴图
//!
//! 无论哪种来源，输出都是 `Vec<RgbaImage>`，每张尺寸相同、
//! 顺序就是 layer 0..N。上层（`gpu.rs`）只认这个格式。

use std::path::Path;

use image::{RgbaImage, imageops};

/// 合图的格子边长（合图模式用）
pub const ATLAS_TILE_SIZE: u32 = 16;
/// 合图路径
pub const ATLAS_PATH: &str = "assets/textures/atlas.png";

/// 分图模式：按 layer 顺序排列（0=石头, 1=泥土, 2=草顶面, 3=草侧面）
pub const PART_FILES: [&str; 4] = [
    "assets/textures/石头.png",
    "assets/textures/泥土.png",
    "assets/textures/草方块_顶部.png",
    "assets/textures/草方块_侧面.png",
];

/// 统一缩放到的边长（0 = 保持原尺寸）
///
/// 素材若是 1072px 而屏幕上一个方块只占 30~60 像素，缩小时若没有 mipmap，
/// 采样会「随机」挑 texel，相机一动就闪烁。降到 64 已能明显缓解，
/// 再配合自动 mipmap 就基本消失。
pub const TARGET_TILE_SIZE: u32 = 64;

/// 读取全部方块贴图。返回的每张图尺寸相同。
pub fn load_tiles() -> Vec<RgbaImage> {
    if Path::new(ATLAS_PATH).exists() {
        match load_atlas_grid() {
            Ok(tiles) => {
                log::info!("已加载合图 {ATLAS_PATH}，切出 {} 格", tiles.len());
                return tiles;
            }
            Err(err) => log::warn!("合图解析失败（{err}），尝试分图模式"),
        }
    }

    if let Some(tiles) = load_parts() {
        return tiles;
    }

    log::warn!("素材不全，使用程序生成的占位贴图");
    placeholder_tiles()
}

/// 合图 → 按行优先切成若干张 tile
fn load_atlas_grid() -> Result<Vec<RgbaImage>, Box<dyn std::error::Error>> {
    let img = image::open(ATLAS_PATH)?.to_rgba8();
    let tile = if TARGET_TILE_SIZE == 0 {
        ATLAS_TILE_SIZE
    } else {
        TARGET_TILE_SIZE
    };

    let cols = (img.width() / ATLAS_TILE_SIZE).max(1);
    let rows = (img.height() / ATLAS_TILE_SIZE).max(1);

    let mut tiles = Vec::with_capacity((cols * rows) as usize);
    for row in 0..rows {
        for col in 0..cols {
            let sub = imageops::crop_imm(
                &img,
                col * ATLAS_TILE_SIZE,
                row * ATLAS_TILE_SIZE,
                ATLAS_TILE_SIZE,
                ATLAS_TILE_SIZE,
            )
            .to_image();
            // thumbnail：快速整数缩略算法（近似盒式滤波）。
            // 从 1072px 缩到 64px 时它比 Lanczos3 快一两个数量级，
            // 而且「大幅缩小」场景下两者的视觉差异可以忽略。
            tiles.push(imageops::thumbnail(&sub, tile, tile));
        }
    }
    Ok(tiles)
}

/// 四张分图 → 各自缩放到统一尺寸
fn load_parts() -> Option<Vec<RgbaImage>> {
    let mut images = Vec::with_capacity(PART_FILES.len());
    for path in PART_FILES {
        let p = Path::new(path);
        if !p.exists() {
            log::warn!("缺少贴图：{path}");
            return None;
        }
        match image::open(p) {
            Ok(img) => images.push(img.to_rgba8()),
            Err(err) => {
                log::warn!("贴图解析失败 {path}：{err}");
                return None;
            }
        }
    }

    let source_tile = images.iter().map(|i| i.width().max(i.height())).max()?;
    let tile = if TARGET_TILE_SIZE == 0 {
        source_tile
    } else {
        TARGET_TILE_SIZE
    };

    let tiles: Vec<RgbaImage> = images
        .iter()
        .map(|img| imageops::thumbnail(img, tile, tile))
        .collect();

    log::info!(
        "已加载 {} 张方块贴图：原始 {}px → 每张 {}px",
        tiles.len(),
        source_tile,
        tile
    );
    Some(tiles)
}

/// 程序生成的占位贴图：带噪点的纯色块
fn placeholder_tiles() -> Vec<RgbaImage> {
    let size = if TARGET_TILE_SIZE == 0 {
        16
    } else {
        TARGET_TILE_SIZE
    };

    let mut stone = RgbaImage::new(size, size);
    let mut dirt = RgbaImage::new(size, size);
    let mut grass_top = RgbaImage::new(size, size);
    let mut grass_side = RgbaImage::new(size, size);

    for y in 0..size {
        for x in 0..size {
            let n = (hash2(x * size / 64 + 1, y * size / 64 + 1, 0x51) % 25) as i32 - 12;
            stone.put_pixel(x, y, px([128, 128, 132], n));
            dirt.put_pixel(x, y, px([122, 92, 64], n));
            grass_top.put_pixel(x, y, px([92, 174, 78], n));

            // 草侧面：上方约 1/4 是草，其余是泥土
            let is_top = y < (size / 4).max(1);
            grass_side.put_pixel(
                x,
                y,
                if is_top {
                    px([92, 174, 78], n)
                } else {
                    px([122, 92, 64], n)
                },
            );
        }
    }

    vec![stone, dirt, grass_top, grass_side]
}

fn px(base: [u8; 3], n: i32) -> image::Rgba<u8> {
    image::Rgba([
        (base[0] as i32 + n).clamp(0, 255) as u8,
        (base[1] as i32 + n).clamp(0, 255) as u8,
        (base[2] as i32 + n).clamp(0, 255) as u8,
        255,
    ])
}

fn hash2(x: u32, y: u32, salt: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}
