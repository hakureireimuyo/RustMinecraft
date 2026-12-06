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
//! # 为什么不用「图集 + mip」
//!
//! 图集里相邻格子是不同的方块。mip 降采样平均的是**整张图**，
//! 于是上层 mip 会把邻居的颜色混进方块边缘 —— 这就是经典的「渗色」。
//! 用纹理数组（每个 tile 一层）后，每层独立生成 mip，问题自然消失。

use image::RgbaImage;

/// 生成完整的 mip 链（含 level 0 原图）。
pub fn generate(tile: &RgbaImage) -> Vec<RgbaImage> {
    let mut chain = Vec::new();
    chain.push(tile.clone());

    let mut current = tile.clone();
    while current.width() > 1 || current.height() > 1 {
        current = downsample_half(&current);
        chain.push(current.clone());
    }

    chain
}

/// 2×2 盒式滤波：每个目标像素 = 源图 2×2 方块的平均值。
///
/// 盒式滤波（box filter）是最简单也最常用的 mip 生成方式。
/// 更好的方案是 Kaiser / Lanczos 加权的 mip，但差异在方块贴图上几乎看不出来。
fn downsample_half(src: &RgbaImage) -> RgbaImage {
    let dst_w = (src.width() / 2).max(1);
    let dst_h = (src.height() / 2).max(1);
    let mut dst = RgbaImage::new(dst_w, dst_h);

    for y in 0..dst_h {
        for x in 0..dst_w {
            let mut acc = [0u32; 4];
            let mut count = 0u32;

            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(src.width() - 1);
                    let sy = (y * 2 + dy).min(src.height() - 1);
                    let p = src.get_pixel(sx, sy);
                    for c in 0..4 {
                        acc[c] += p[c] as u32;
                    }
                    count += 1;
                }
            }

            let avg = |c: usize| (acc[c] / count.max(1)) as u8;
            dst.put_pixel(
                x,
                y,
                image::Rgba([avg(0), avg(1), avg(2), avg(3)]),
            );
        }
    }

    dst
}
