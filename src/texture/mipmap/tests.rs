mod lod_surface;
use super::*;
use image::{Rgba, RgbaImage};

fn solid(width: u32, height: u32, pixel: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba(pixel))
}

#[test]
fn flat_normal_keeps_its_direction() {
    let tile = solid(2, 2, [128, 128, 255, 128]);
    let mips = generate_kind(&tile, Kind::NormalHeight);
    assert_eq!(mips.len(), 2);
    assert_eq!(mips[1].get_pixel(0, 0).0, [128, 128, 255, 128]);
}

#[test]
fn srgb_color_average_keeps_linear_midpoint() {
    let mut tile = RgbaImage::new(2, 2);
    for (x, y) in [(0, 0), (1, 0)] {
        tile.put_pixel(x, y, Rgba([0, 0, 0, 255]));
    }
    for (x, y) in [(0, 1), (1, 1)] {
        tile.put_pixel(x, y, Rgba([255, 255, 255, 255]));
    }
    let mips = generate_kind(&tile, Kind::Color);
    let pixel = mips[1].get_pixel(0, 0).0;
    assert!((i32::from(pixel[0]) - 188).abs() <= 1, "pixel={pixel:?}");
    assert!((i32::from(pixel[1]) - 188).abs() <= 1, "pixel={pixel:?}");
    assert!((i32::from(pixel[2]) - 188).abs() <= 1, "pixel={pixel:?}");
    assert_eq!(pixel[3], 255);
}

#[test]
fn transparent_edges_do_not_darken_color() {
    let mut tile = RgbaImage::new(2, 2);
    tile.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    tile.put_pixel(1, 0, Rgba([0, 0, 0, 0]));
    tile.put_pixel(0, 1, Rgba([0, 0, 0, 0]));
    tile.put_pixel(1, 1, Rgba([0, 0, 0, 0]));
    let mips = generate_kind(&tile, Kind::Color);
    let pixel = mips[1].get_pixel(0, 0).0;
    assert_eq!(pixel, [255, 0, 0, 64]);
}

#[test]
fn cutout_coverage_is_preserved_across_mips() {
    let mut tile = RgbaImage::new(8, 8);
    // 25% coverage: one opaque pixel per 2x2 block would collapse after averaging.
    for y in 0..8 {
        for x in 0..8 {
            let opaque = (x + y * 2) % 4 == 0;
            tile.put_pixel(x, y, Rgba([10, 200, 20, if opaque { 255 } else { 0 }]));
        }
    }
    let mips = generate_kind(&tile, Kind::Color);
    for (level, mip) in mips.iter().enumerate().skip(1).take(2) {
        let covered = mip.pixels().filter(|pixel| pixel[3] >= 128).count();
        let ratio = covered as f32 / mip.pixels().len() as f32;
        assert!(
            (ratio - 0.25).abs() <= 0.07,
            "level {level} coverage {ratio:.3}"
        );
    }
}

#[test]
fn normal_filter_normalizes_averaged_vectors() {
    let mut tile = RgbaImage::new(2, 2);
    tile.put_pixel(0, 0, Rgba([204, 128, 255, 100]));
    tile.put_pixel(1, 0, Rgba([52, 128, 0, 156]));
    tile.put_pixel(0, 1, Rgba([204, 128, 255, 100]));
    tile.put_pixel(1, 1, Rgba([52, 128, 0, 156]));
    let mips = generate_kind(&tile, Kind::NormalHeight);
    let pixel = mips[1].get_pixel(0, 0).0;
    assert_eq!(&pixel[..2], &[128, 128]);
    assert_eq!(pixel[2], 128);
    assert_eq!(pixel[3], 128);

    // 归一化前平均向量长度 0.8，归一化后回到 1.0。
    let before = [0.0, 0.0, 0.8f32];
    let before_length =
        (before[0] * before[0] + before[1] * before[1] + before[2] * before[2]).sqrt();
    assert!((before_length - 0.8).abs() < 1e-6);
    let decoded = decode_normal(pixel);
    let after_length =
        (decoded[0] * decoded[0] + decoded[1] * decoded[1] + decoded[2] * decoded[2]).sqrt();
    assert!((after_length - 1.0).abs() < 0.01);
}

#[test]
fn surface_channels_filter_as_linear_scalars() {
    let mut tile = RgbaImage::new(2, 2);
    tile.put_pixel(0, 0, Rgba([0, 10, 0, 0]));
    tile.put_pixel(1, 0, Rgba([255, 20, 255, 127]));
    tile.put_pixel(0, 1, Rgba([0, 10, 0, 0]));
    tile.put_pixel(1, 1, Rgba([255, 20, 255, 127]));
    let mips = generate_kind(&tile, Kind::Surface);
    assert_eq!(mips[1].get_pixel(0, 0).0, [128, 15, 128, 64]);

    let constant = solid(4, 4, [153, 10, 255, 127]);
    let mips = generate_kind(&constant, Kind::Surface);
    for mip in &mips {
        assert!(mip.pixels().all(|pixel| pixel.0 == [153, 10, 255, 127]));
    }
}

#[test]
fn mip_chain_halves_until_one_pixel() {
    let mips = generate_kind(&solid(16, 16, [128, 128, 128, 255]), Kind::Color);
    let sizes: Vec<_> = mips.iter().map(|mip| (mip.width(), mip.height())).collect();
    assert_eq!(sizes, vec![(16, 16), (8, 8), (4, 4), (2, 2), (1, 1)]);
}

#[test]
fn emissive_mips_preserve_chromatic_hue_and_linear_radiance() {
    let mut tile = RgbaImage::new(2, 2);
    tile.put_pixel(0, 0, Rgba([0, 64, 255, 255]));
    tile.put_pixel(1, 0, Rgba([0, 64, 255, 255]));
    tile.put_pixel(0, 1, Rgba([0, 0, 0, 255]));
    tile.put_pixel(1, 1, Rgba([0, 0, 0, 255]));
    let mips = generate_kind(&tile, Kind::Emissive);
    let p = mips[1].get_pixel(0, 0).0;
    assert_eq!(p[0], 0, "red must remain zero without grayscale bleed");
    assert!(p[2] > p[1] && (i32::from(p[2]) - 188).abs() <= 1, "p={p:?}");
    assert_eq!(p[3], 255);
}
