//! mipmap 生成（纯 CPU）。
//!
//! # mipmap 是什么
//!
//! 一张贴图 + 一串逐级减半的缩小版：$N\times N \to N/2 \to N/4 \to \dots \to 1\times1$。
//! 渲染远处物体时，GPU 按屏幕上的实际像素密度挑一级采样，
//! 避免「一个像素对应几十个 texel」造成的**闪烁（shimmer）**和摩尔纹。
//!
//! ```text
//! level 0:  64×64
//! level 1:  32×32   （每 2×2 平均成 1 个像素）
//! level 2:  16×16
//! ...
//! level 6:  1×1
//! ```
//!
//! # 为什么要自己生成
//!
//! wgpu 不会自动生成 mip；要么在 CPU 上算好逐级上传，要么用额外的渲染/计算 pass。
//! 这里选 CPU：代码直观，而且方块贴图很小，代价可以忽略。
//!
//! # 按材质语义过滤
//!
//! 三张纹理数组的通道语义不同：颜色是 sRGB + 透明度，法线/高度是线性方向与标量，
//! 表面参数是光滑度/金属度/自发光。直接在编码字节上求平均会让颜色变暗、法线变短、
//! 树叶透明边发黑，所以颜色按线性光照预乘平均，法线恢复正 Z 后归一化，AO、高度和
//! 表面参数按线性标量过滤。
//!
//! # 为什么不用「图集 + mip」
//!
//! 图集里相邻格子是不同的方块。mip 降采样平均的是**整张图**，
//! 于是上层 mip 会把邻居的颜色混进方块边缘 —— 这就是经典的「渗色」。
//! 用纹理数组（每个 tile 一层）后，每层独立生成 mip，问题自然消失。

use image::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// sRGB 颜色 + 线性透明度。
    Color,
    /// R/G 法线（128 中心）、B 材质 AO、A 高度（128 中性）。
    NormalHeight,
    /// R 光滑度、G 反射参数、B 金属标志、A 保留标量，全部按线性标量过滤。
    Surface,
    /// sRGB 彩色自发光：在线性辐射率域直接求平均再编码回 sRGB，不做 Alpha 裁剪重排。
    Emissive,
}

/// 生成完整的 mip 链（含 level 0 原图），默认按颜色/透明度语义过滤。
pub fn generate(tile: &RgbaImage) -> Vec<RgbaImage> {
    generate_kind(tile, Kind::Color)
}

/// 按通道语义生成 mip 链；level 0 保留原始字节，后续级别逐级过滤。
pub fn generate_kind(tile: &RgbaImage, kind: Kind) -> Vec<RgbaImage> {
    let mut chain = Vec::new();
    chain.push(tile.clone());

    let mut current = tile.clone();
    while current.width() > 1 || current.height() > 1 {
        current = downsample_half(&current, kind);
        chain.push(current.clone());
    }

    chain
}

fn downsample_half(src: &RgbaImage, kind: Kind) -> RgbaImage {
    match kind {
        Kind::Color => downsample_color(src),
        Kind::NormalHeight => downsample_normal_height(src),
        Kind::Surface => downsample_surface(src),
        Kind::Emissive => downsample_emissive(src),
    }
}

fn block_samples(src: &RgbaImage, x: u32, y: u32) -> impl Iterator<Item = [u8; 4]> + '_ {
    (0..2).flat_map(move |dy| {
        (0..2).map(move |dx| {
            let sx = (x * 2 + dx).min(src.width() - 1);
            let sy = (y * 2 + dy).min(src.height() - 1);
            src.get_pixel(sx, sy).0
        })
    })
}

pub(super) fn srgb_to_linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(super) fn linear_to_srgb(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let encoded = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

fn downsample_color(src: &RgbaImage) -> RgbaImage {
    let dst_w = (src.width() / 2).max(1);
    let dst_h = (src.height() / 2).max(1);
    let mut dst = RgbaImage::new(dst_w, dst_h);

    let source_covered = src.pixels().filter(|pixel| pixel[3] >= 128).count() as f32
        / (src.width() * src.height()).max(1) as f32;

    for y in 0..dst_h {
        for x in 0..dst_w {
            let mut premultiplied = [0.0f32; 3];
            let mut alpha_sum = 0.0f32;
            let mut count = 0.0f32;

            for p in block_samples(src, x, y) {
                let alpha = f32::from(p[3]) / 255.0;
                let linear = [
                    srgb_to_linear(p[0]),
                    srgb_to_linear(p[1]),
                    srgb_to_linear(p[2]),
                ];
                for channel in 0..3 {
                    premultiplied[channel] += linear[channel] * alpha;
                }
                alpha_sum += alpha;
                count += 1.0;
            }

            let alpha = alpha_sum / count.max(1.0);
            let linear = if alpha_sum > 1e-6 {
                premultiplied.map(|value| value / alpha_sum)
            } else {
                [0.0; 3]
            };
            dst.put_pixel(
                x,
                y,
                image::Rgba([
                    linear_to_srgb(linear[0]),
                    linear_to_srgb(linear[1]),
                    linear_to_srgb(linear[2]),
                    (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }

    preserve_alpha_coverage(&mut dst, source_covered);
    dst
}

fn downsample_emissive(src: &RgbaImage) -> RgbaImage {
    let dst_w = (src.width() / 2).max(1);
    let dst_h = (src.height() / 2).max(1);
    let mut dst = RgbaImage::new(dst_w, dst_h);

    for y in 0..dst_h {
        for x in 0..dst_w {
            let mut linear = [0.0f32; 3];
            let mut count = 0.0f32;
            for p in block_samples(src, x, y) {
                linear[0] += srgb_to_linear(p[0]);
                linear[1] += srgb_to_linear(p[1]);
                linear[2] += srgb_to_linear(p[2]);
                count += 1.0;
            }
            let inv = 1.0 / count.max(1.0);
            dst.put_pixel(
                x,
                y,
                image::Rgba([
                    linear_to_srgb(linear[0] * inv),
                    linear_to_srgb(linear[1] * inv),
                    linear_to_srgb(linear[2] * inv),
                    255,
                ]),
            );
        }
    }

    dst
}

/// 按 0.5 裁剪阈值尽量维持源级的覆盖比例。
///
/// 颜色 block 平均后 alpha 低于 0.5 时，叶片的细小透明区会在低 mip 整片消失；
/// 这里只调整阈值两侧的极值，不改变颜色通道，使下一级仍保留相近数量的可裁剪像素。
fn preserve_alpha_coverage(dst: &mut RgbaImage, source_coverage: f32) {
    if source_coverage <= 0.0 || source_coverage >= 1.0 || dst.width() * dst.height() == 0 {
        return;
    }
    let count = (dst.width() * dst.height()) as usize;
    let target_covered = (source_coverage * count as f32).round() as usize;
    if target_covered == 0 || target_covered >= count {
        return;
    }

    let mut order: Vec<usize> = (0..count).collect();
    let alphas: Vec<u8> = dst.pixels().map(|pixel| pixel[3]).collect();
    order.sort_by_key(|&index| alphas[index]);
    let split = count - target_covered;
    for (position, &index) in order.iter().enumerate() {
        let x = (index % dst.width() as usize) as u32;
        let y = (index / dst.width() as usize) as u32;
        let pixel = dst.get_pixel_mut(x, y);
        pixel[3] = if position < split {
            pixel[3].min(127)
        } else {
            pixel[3].max(128)
        };
    }
}

fn decode_normal(pixel: [u8; 4]) -> [f32; 3] {
    let x = (f32::from(pixel[0]) - 128.0) / 127.0;
    let y = (f32::from(pixel[1]) - 128.0) / 127.0;
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    [x, y, z]
}

fn encode_normal(vector: [f32; 3]) -> [u8; 2] {
    let length = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    let normalized = if length > 1e-6 {
        vector.map(|value| value / length)
    } else {
        [0.0, 0.0, 1.0]
    };
    [
        (128.0 + normalized[0] * 127.0).round().clamp(0.0, 255.0) as u8,
        (128.0 + normalized[1] * 127.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn downsample_normal_height(src: &RgbaImage) -> RgbaImage {
    let dst_w = (src.width() / 2).max(1);
    let dst_h = (src.height() / 2).max(1);
    let mut dst = RgbaImage::new(dst_w, dst_h);

    for y in 0..dst_h {
        for x in 0..dst_w {
            let mut normal = [0.0f32; 3];
            let mut ao = 0.0f32;
            let mut height = 0.0f32;
            let mut count = 0.0f32;
            for p in block_samples(src, x, y) {
                let decoded = decode_normal(p);
                for axis in 0..3 {
                    normal[axis] += decoded[axis];
                }
                ao += f32::from(p[2]);
                height += f32::from(p[3]);
                count += 1.0;
            }
            let xy = encode_normal(normal);
            dst.put_pixel(
                x,
                y,
                image::Rgba([
                    xy[0],
                    xy[1],
                    (ao / count).round().clamp(0.0, 255.0) as u8,
                    (height / count).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }

    dst
}

fn downsample_surface(src: &RgbaImage) -> RgbaImage {
    let dst_w = (src.width() / 2).max(1);
    let dst_h = (src.height() / 2).max(1);
    let mut dst = RgbaImage::new(dst_w, dst_h);

    for y in 0..dst_h {
        for x in 0..dst_w {
            let mut sums = [0.0f32; 4];
            let mut count = 0.0f32;
            for p in block_samples(src, x, y) {
                for channel in 0..4 {
                    sums[channel] += f32::from(p[channel]);
                }
                count += 1.0;
            }
            let average = |channel: usize| (sums[channel] / count).round().clamp(0.0, 255.0) as u8;
            dst.put_pixel(
                x,
                y,
                image::Rgba([average(0), average(1), average(2), average(3)]),
            );
        }
    }

    dst
}

#[cfg(test)]
#[path = "mipmap/tests.rs"]
mod tests;
