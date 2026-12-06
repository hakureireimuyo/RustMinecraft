//! GPU 侧：把一组 tile 上传成 **纹理数组**（texture array）。
//!
//! # 为什么是纹理数组而不是图集
//!
//! | | 图集 atlas | 纹理数组 texture_2d_array |
//! |---|---|---|
//! | UV | 需要把格子矩形换算成整图 UV | 每层独立 0..1，简单 |
//! | mipmap | **会渗色**（降采样跨格子平均） | 每层独立，完全无渗色 |
//! | 采样 | `textureSample(tex, s, uv)` | `textureSample(tex, s, uv, layer)` |
//! | 限制 | 无 | 所有层必须同尺寸、层数有上限（通常 ≥256） |
//!
//! 方块贴图天然满足「同尺寸」这个前提，所以纹理数组是更合适的选择。
//!
//! # 上传流程
//!
//! ```text
//! for layer in 0..N:
//!     for level in 0..mips:
//!         write_texture(origin.z = layer, mip_level = level, 该层的 level 数据)
//! ```
//!
//! `origin.z` 是数组层索引（三维坐标里的 z），这是纹理数组和普通 2D 纹理唯一的区别。

use image::RgbaImage;

use crate::texture::mipmap;

pub struct AtlasTexture {
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    pub layers: u32,
    pub mip_levels: u32,
    pub tile_size: u32,
}

pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tiles: &[RgbaImage],
) -> AtlasTexture {
    assert!(!tiles.is_empty(), "至少要有一张方块贴图");

    let tile_size = tiles[0].width().max(tiles[0].height());
    let layers = tiles.len() as u32;

    // 每层单独生成 mip 链（这一步就是「不渗色」的关键）
    let mips: Vec<Vec<RgbaImage>> = tiles.iter().map(mipmap::generate).collect();
    let mip_levels = mips[0].len() as u32;

    let size = wgpu::Extent3d {
        width: tile_size,
        height: tile_size,
        depth_or_array_layers: layers,
    };

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("block-texture-array"),
        size,
        mip_level_count: mip_levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // 贴图是 sRGB 数据；采样时硬件自动解码成线性值
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    for (layer, chain) in mips.iter().enumerate() {
        for (level, image) in chain.iter().enumerate() {
            let size = wgpu::Extent3d {
                width: image.width(),
                height: image.height(),
                depth_or_array_layers: 1,
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                image.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * image.width()),
                    rows_per_image: Some(image.height()),
                },
                size,
            );
        }
    }

    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("block-texture-array-view"),
        // 明确声明这是「2D 数组」，shader 里才能用 texture_2d_array 接收
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("block-sampler"),
        // Repeat：贪心合并出来的大矩形，UV 会超过 1（按方块平铺）
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        // 放大：最近邻，保持像素块的锐利边缘
        mag_filter: wgpu::FilterMode::Nearest,
        // 缩小 + 级间：线性，配合 mipmap 让远处平滑、不闪烁
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        lod_min_clamp: 0.0,
        lod_max_clamp: mip_levels as f32,
        compare: None,
        anisotropy_clamp: 1,
        border_color: None,
    });

    log::info!(
        "纹理数组：{} 层 × {}px，{} 级 mipmap",
        layers,
        tile_size,
        mip_levels
    );

    AtlasTexture {
        view,
        sampler,
        layers,
        mip_levels,
        tile_size,
    }
}
