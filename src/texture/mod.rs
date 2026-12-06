//! 纹理图集（atlas）。
//!
//! # 为什么要图集
//!
//! 如果每种方块一张贴图，一个区块就得在几十个 `bind group` 之间来回切换，
//! 还会带来多次 draw call。把几百张小图拼成一张大图后，
//! **所有方块共用一次绑定、一次绘制**。
//!
//! # 关键概念
//!
//! - `TextureFormat::Rgba8UnormSrgb`：PNG 通常是 sRGB 编码的，
//!   用 sRGB 格式让硬件在采样时自动解码成线性值。用错格式会让画面整体变暗/发灰。
//! - `FilterMode::Nearest`：像素风的正确选择。线性过滤会把相邻像素混在一起，
//!   方块边缘会「糊」掉。
//! - **半像素内缩**：UV 正好落在格子边界上时，采样可能取到隔壁格子的像素
//!   （浮点误差导致）。把 UV 往格子内部缩半个像素就能避免渗色。
//! - mipmap 暂时不开：图集 + mipmap 会让远处不同格子互相混色，
//!   真要做需要手动生成 mip 或者改用纹理数组（texture array）。
//!
//! # 图集布局约定
//!
//! `assets/textures/atlas.png`，每格 16×16，按「从左到右、从上到下」编号：
//!
//! ```text
//!   +----+----+----+----+
//!   | 0  | 1  | 2  | 3  |     0 = 石头
//!   +----+----+----+----+     1 = 泥土
//!   | 4  | 5  | 6  | 7  |     2 = 草顶面
//!   +----+----+----+----+     3 = 草侧面
//! ```
//!
//! 文件不存在时自动生成占位图集，程序照样能跑。

use std::path::Path;

/// 单个格子的边长（像素）
pub const TILE_SIZE: u32 = 16;
/// 图集路径（相对于项目根目录）
pub const ATLAS_PATH: &str = "assets/textures/atlas.png";

/// 纯 CPU 侧的图集布局信息。mesher 用它把「格子索引」换算成 UV。
/// 与 GPU 资源解耦，方便单测。
#[derive(Clone, Copy, Debug)]
pub struct AtlasLayout {
    pub width: u32,
    pub height: u32,
    pub tile_size: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
}

impl AtlasLayout {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            tile_size: TILE_SIZE,
            tiles_x: (width / TILE_SIZE).max(1),
            tiles_y: (height / TILE_SIZE).max(1),
        }
    }

    /// 某个格子在图集中的 UV 矩形：(u0, v0) 左上角、(u1, v1) 右下角。
    ///
    /// 注意 V 轴方向：图像的 y 轴向下，世界坐标的 y 轴向上。
    /// 这里返回「图像空间」的 UV，朝哪边由 mesher 的逐面映射决定。
    pub fn tile_rect(&self, tile: u16) -> ([f32; 2], [f32; 2]) {
        let total = (self.tiles_x * self.tiles_y).max(1);
        // 索引越界时取模，避免用户给的图集比预期小导致 panic
        let t = tile as u32 % total;
        let tx = t % self.tiles_x;
        let ty = t / self.tiles_x;

        // 半像素内缩，防止采样到隔壁格子
        const INSET: f32 = 0.5;
        let x0 = tx as f32 * self.tile_size as f32 + INSET;
        let y0 = ty as f32 * self.tile_size as f32 + INSET;
        let x1 = (tx + 1) as f32 * self.tile_size as f32 - INSET;
        let y1 = (ty + 1) as f32 * self.tile_size as f32 - INSET;

        let (w, h) = (self.width as f32, self.height as f32);
        ([x0 / w, y0 / h], [x1 / w, y1 / h])
    }
}

/// GPU 侧图集资源
pub struct TextureAtlas {
    pub layout: AtlasLayout,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
}

impl TextureAtlas {
    pub fn load(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let image = load_or_placeholder();
        let layout = AtlasLayout::new(image.width(), image.height());
        log::info!(
            "纹理图集：{}x{}，{}x{} 格（每格 {}px）",
            layout.width,
            layout.height,
            layout.tiles_x,
            layout.tiles_y,
            layout.tile_size
        );

        let size = wgpu::Extent3d {
            width: layout.width,
            height: layout.height,
            depth_or_array_layers: 1,
        };

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas-texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // PNG 是 sRGB 数据 → 必须用 sRGB 格式，硬件采样时自动解码成线性值
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            image.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * layout.width),
                rows_per_image: Some(layout.height),
            },
            size,
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        // 像素风：最近邻 + 夹边
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            compare: None,
            anisotropy_clamp: 1,
            border_color: None,
        });

        Self {
            layout,
            view,
            sampler,
        }
    }
}

/// 优先读 `assets/textures/atlas.png`，读不到就生成占位图集。
fn load_or_placeholder() -> image::RgbaImage {
    if Path::new(ATLAS_PATH).exists() {
        match image::open(ATLAS_PATH) {
            Ok(img) => {
                log::info!("已加载纹理图集：{ATLAS_PATH}");
                return img.to_rgba8();
            }
            Err(err) => log::warn!("纹理图集解析失败（{err}），改用占位图集"),
        }
    } else {
        log::warn!("未找到 {ATLAS_PATH}，使用程序生成的占位图集");
    }
    placeholder_atlas()
}

/// 生成一张 4×4 格（64×64）的占位图集。
///
/// 只用前 4 格：石头 / 泥土 / 草顶面 / 草侧面。
/// 每格加一点伪随机噪点，旋转视角时能看出纹理细节（纯色会显得像塑料）。
fn placeholder_atlas() -> image::RgbaImage {
    const COLS: u32 = 4;
    const ROWS: u32 = 4;

    let mut img = image::RgbaImage::new(COLS * TILE_SIZE, ROWS * TILE_SIZE);

    fill_tile(&mut img, 0, 0, [128, 128, 132], 0x51); // 石头
    fill_tile(&mut img, 1, 0, [122, 92, 64], 0x92); // 泥土
    fill_tile(&mut img, 2, 0, [92, 174, 78], 0x13); // 草顶面
    fill_tile(&mut img, 3, 0, [122, 92, 64], 0x92); // 草侧面：先铺泥土

    // 草侧面：最上面 4 行画成草色
    {
        let x0 = 3 * TILE_SIZE;
        for y in 0..4 {
            for x in 0..TILE_SIZE {
                let c = shade([92, 174, 78], x, y, 0x13);
                img.put_pixel(x0 + x, y, image::Rgba([c[0], c[1], c[2], 255]));
            }
        }
    }

    img
}

fn fill_tile(img: &mut image::RgbaImage, col: u32, row: u32, base: [u8; 3], salt: u32) {
    let x0 = col * TILE_SIZE;
    let y0 = row * TILE_SIZE;
    for y in 0..TILE_SIZE {
        for x in 0..TILE_SIZE {
            let c = shade(base, x, y, salt);
            img.put_pixel(x0 + x, y0 + y, image::Rgba([c[0], c[1], c[2], 255]));
        }
    }
}

/// 给基础色加一点确定性噪点
fn shade(base: [u8; 3], x: u32, y: u32, salt: u32) -> [u8; 3] {
    let n = (hash2(x, y, salt) % 25) as i32 - 12;
    [
        (base[0] as i32 + n).clamp(0, 255) as u8,
        (base[1] as i32 + n).clamp(0, 255) as u8,
        (base[2] as i32 + n).clamp(0, 255) as u8,
    ]
}

fn hash2(x: u32, y: u32, salt: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}
