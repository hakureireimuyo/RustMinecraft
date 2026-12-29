//! Resource discovery, face selection and built-in fallback tiles.

use image::{Rgba, RgbaImage};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Indexed in WGSL face order: 0=+X(right), 1=-X(left), 2=+Y_mc/+Z_bl(top), 3=bottom, 4=front, 5=back.
pub(super) const FACE_NAMES: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];

pub(super) struct BlockBindingRecord {
    pub(super) id: String,
    pub(super) mode: String,
    pub(super) all_material: String,
    pub(super) faces: HashMap<String, String>,
}

#[derive(Clone, Copy)]
pub(super) enum FaceAction<'a> {
    Unchanged,
    Clear,
    Bind(&'a str),
}

impl BlockBindingRecord {
    /// Unassigned blocks or omitted face rows preserve lower-priority packs;
    /// an explicit empty face row in `faces` mode clears to solid fallback color.
    pub(super) fn resolved_faces(&self) -> [FaceAction<'_>; 6] {
        if self.mode == "faces" {
            if self.faces.is_empty() {
                return [FaceAction::Unchanged; 6];
            }
            let mut out = [FaceAction::Unchanged; 6];
            for (i, face) in FACE_NAMES.iter().enumerate() {
                out[i] = match self.faces.get(*face).map(|s| s.trim()) {
                    None => FaceAction::Unchanged,
                    Some("") => FaceAction::Clear,
                    Some(mat) => FaceAction::Bind(mat),
                };
            }
            out
        } else {
            let mat = self.all_material.trim();
            if mat.is_empty() {
                [FaceAction::Unchanged; 6]
            } else {
                [FaceAction::Bind(mat); 6]
            }
        }
    }
}

pub(super) struct Tile {
    pub(super) color: RgbaImage,
    pub(super) normal: RgbaImage,
    pub(super) surface: RgbaImage,
    pub(super) emissive: RgbaImage,
    pub(super) has_height: bool,
    pub(super) has_normal_ao: bool,
    pub(super) has_opacity: bool,
}

pub(super) fn roughness_byte_to_smoothness(byte: u8) -> u8 {
    // Neutral authoring roughness 128 represents 0.5 -> smoothness 75.
    let r = if byte == 128 {
        0.5_f32
    } else {
        f32::from(byte) / 255.0
    };
    ((1.0 - r.sqrt()) * 255.0).round().clamp(0.0, 255.0) as u8
}

impl Tile {
    pub(super) fn missing() -> Self {
        let pixel = |rgba| RgbaImage::from_pixel(1, 1, Rgba(rgba));
        Self {
            color: pixel([128, 128, 128, 255]),
            normal: pixel([128, 128, 255, 128]),
            surface: pixel([75, 10, 0, 0]),
            emissive: pixel([0, 0, 0, 255]),
            has_height: false,
            has_normal_ao: false,
            has_opacity: false,
        }
    }

    // Match the editable Blender starter tiles when no SQLite pack is installed.
    // Every named mesh material, including the entire torch, occupies one layer.
    pub(super) fn mesh_fallback(name: &str) -> Option<Self> {
        let rgb = match name {
            "torch" => [129, 79, 42],
            "stone_slab" => [124, 124, 126],
            "brick" => [151, 124, 101],
            "soot" => [61, 51, 48],
            "embers" => [247, 104, 33],
            "iron" => [104, 126, 144],
            "timber" => [146, 94, 56],
            _ => return None,
        };
        let color = |y| match name {
            "torch" if y < 4 => [255, 188, 75],
            _ => rgb,
        };
        Some(Self {
            color: RgbaImage::from_fn(16, 16, |_, y| {
                let [r, g, b] = color(y);
                Rgba([r, g, b, 255])
            }),
            emissive: RgbaImage::from_fn(16, 16, |_, y| {
                let [r, g, b] = match name {
                    "torch" if y < 4 => color(y),
                    "embers" => rgb.map(|c| {
                        super::mipmap::linear_to_srgb(super::mipmap::srgb_to_linear(c) * 0.8)
                    }),
                    _ => [0; 3],
                };
                Rgba([r, g, b, 255])
            }),
            ..Self::missing()
        })
    }

    pub(super) fn transparent_fallback(id: crate::world::block::BlockId) -> Self {
        use crate::world::block;
        let [r, g, b] = block::INFO[id as usize].color;
        let color = RgbaImage::from_fn(16, 16, |x, y| {
            let alpha = match id {
                block::OAK_LEAVES => {
                    // A repeatable 16x16 cutout shared by the colour and shadow passes.
                    let hash = (x + 16 * y).wrapping_mul(0x9e37_79b9);
                    if (hash ^ hash.rotate_left(13)) >> 30 == 0 {
                        0
                    } else {
                        255
                    }
                }
                _ if block::is_glass(id) => {
                    let edge = x == 0 || y == 0 || x == 15 || y == 15;
                    if edge {
                        108
                    } else if id == block::GLASS {
                        40
                    } else {
                        78
                    }
                }
                block::ICE => 116,
                _ => unreachable!(),
            };
            Rgba([r, g, b, alpha])
        });
        Self {
            color,
            has_opacity: true,
            ..Self::missing()
        }
    }
}

// Pack linear RGB for WGSL unpack4x8unorm without allocating texture array layers.
pub(super) fn fallback_color(name: &str, face: usize) -> u32 {
    use crate::world::block;
    let id = block::id_named(name).unwrap_or(block::STONE);
    let rgb = if id == block::DRY_GRASS && FACE_NAMES[face] != "top" {
        [142, 129, 80]
    } else {
        block::INFO[id as usize].color
    };
    let [r, g, b] =
        rgb.map(|channel| (super::mipmap::srgb_to_linear(channel) * 255.0).round() as u8);
    u32::from_le_bytes([r, g, b, 255])
}

/// The one resource-pack selection rule shared by model installation and material loading:
/// `base.sqlite`, `local.sqlite`, `materials.sqlite`, then the rest by file name; an explicit
/// pack (`MC_RESOURCE_PACK`) is applied last and never loaded twice.
pub(crate) fn discover_packs(
    assets_root: &Path,
    extra: Option<&Path>,
) -> std::io::Result<Vec<PathBuf>> {
    log::info!("材质资源根目录: {}", assets_root.display());
    let directory = assets_root.join("pbr");
    let mut roots = Vec::new();
    if directory.is_dir() {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("sqlite") {
                roots.push(path);
            }
        }
        roots.sort_by_cached_key(|p| {
            let priority = match p.file_name().and_then(|s| s.to_str()) {
                Some("base.sqlite") => 0,
                Some("local.sqlite") => 1,
                Some("materials.sqlite") => 2,
                _ => 3,
            };
            (priority, p.clone())
        });
    }
    if let Some(root) = extra {
        let explicit = root.canonicalize().ok();
        roots.retain(|path| {
            path != root
                && !explicit
                    .as_ref()
                    .is_some_and(|p| path.canonicalize().is_ok_and(|resolved| resolved == *p))
        });
        roots.push(root.to_path_buf());
    }
    Ok(roots)
}

#[cfg(test)]
mod tests;
