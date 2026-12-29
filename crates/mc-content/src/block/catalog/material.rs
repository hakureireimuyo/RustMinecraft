//! glTF material descriptors handed to the host. Pixel decoding stays outside the content crate.
//!
//! A mesh material is either a *named game set* (`textures/<name>/` in resource packs) or a
//! *standard glTF material* whose texture slots and factors are interpreted by the glTF spec.
//! Only texture-less materials whose names the bundled model of the same block already uses
//! keep the named-set meaning; every other material follows its own standard description, so
//! two materials that merely share a name are never merged.
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    /// Relative to the model's own directory, resolved by the host.
    Uri(String),
    /// Complete PNG bytes taken from the GLB `BIN` chunk.
    Embedded(Arc<[u8]>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct StandardMaterial {
    pub base_color_factor: [f32; 4],
    pub base_color: Option<ImageSource>,
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    /// glTF reads roughness from G and metalness from B.
    pub metallic_roughness: Option<ImageSource>,
    pub normal: Option<ImageSource>,
    pub normal_scale: f32,
    /// glTF reads occlusion from R only.
    pub occlusion: Option<ImageSource>,
    pub occlusion_strength: f32,
    pub emissive_factor: [f32; 3],
    pub emissive: Option<ImageSource>,
    /// `MASK` at the mesh pass cutoff of 0.5; `OPAQUE` ignores alpha.
    pub alpha_mask: bool,
}

impl StandardMaterial {
    pub fn images(&self) -> impl Iterator<Item = &ImageSource> {
        [
            &self.base_color,
            &self.metallic_roughness,
            &self.normal,
            &self.occlusion,
            &self.emissive,
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MaterialSource {
    Named,
    Standard(Box<StandardMaterial>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshMaterial {
    pub name: String,
    pub source: MaterialSource,
}

impl MeshMaterial {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source: MaterialSource::Named,
        }
    }

    pub fn standard(&self) -> Option<&StandardMaterial> {
        match &self.source {
            MaterialSource::Named => None,
            MaterialSource::Standard(m) => Some(m),
        }
    }
}

fn unit(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}

/// `agreed` lists the texture-less material names that keep the named-set meaning for this block.
pub(super) fn convert(
    material: &gltf::Material<'_>,
    blob: Option<&[u8]>,
    agreed: &[String],
) -> Result<MeshMaterial, String> {
    let name = material
        .name()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("网格图元缺少材质名")?;
    let image = |texture: gltf::texture::Texture<'_>,
                 tex_coord: u32,
                 slot: &str|
     -> Result<ImageSource, String> {
        if tex_coord != 0 {
            return Err(format!(
                "材质 `{name}` 的 {slot} 使用 TEXCOORD_{tex_coord}，只支持 TEXCOORD_0"
            ));
        }
        match texture.source().source() {
            gltf::image::Source::Uri { uri, mime_type } => {
                if let Some(mime) = mime_type
                    && mime != "image/png"
                {
                    return Err(format!(
                        "材质 `{name}` 的 {slot} 图片类型 `{mime}` 不受支持，只允许 image/png"
                    ));
                }
                Ok(ImageSource::Uri(uri.to_owned()))
            }
            gltf::image::Source::View { view, mime_type } => {
                if mime_type != "image/png" {
                    return Err(format!(
                        "材质 `{name}` 的 {slot} 内嵌图片类型 `{mime_type}` 不受支持，只允许 image/png"
                    ));
                }
                let bytes = blob.unwrap_or(&[]);
                let start = view.offset();
                let end = start
                    .checked_add(view.length())
                    .filter(|&e| e <= bytes.len())
                    .ok_or_else(|| format!("材质 `{name}` 的 {slot} 内嵌图片越界"))?;
                Ok(ImageSource::Embedded(Arc::from(&bytes[start..end])))
            }
        }
    };
    let pbr = material.pbr_metallic_roughness();
    let base_color = pbr
        .base_color_texture()
        .map(|t| image(t.texture(), t.tex_coord(), "baseColorTexture"))
        .transpose()?;
    let metallic_roughness = pbr
        .metallic_roughness_texture()
        .map(|t| image(t.texture(), t.tex_coord(), "metallicRoughnessTexture"))
        .transpose()?;
    let normal_texture = material.normal_texture();
    let normal = normal_texture
        .as_ref()
        .map(|t| image(t.texture(), t.tex_coord(), "normalTexture"))
        .transpose()?;
    let occlusion_texture = material.occlusion_texture();
    let occlusion = occlusion_texture
        .as_ref()
        .map(|t| image(t.texture(), t.tex_coord(), "occlusionTexture"))
        .transpose()?;
    let emissive = material
        .emissive_texture()
        .map(|t| image(t.texture(), t.tex_coord(), "emissiveTexture"))
        .transpose()?;

    let textured = base_color.is_some()
        || metallic_roughness.is_some()
        || normal.is_some()
        || occlusion.is_some()
        || emissive.is_some();
    let alpha_mask = match material.alpha_mode() {
        gltf::material::AlphaMode::Opaque => false,
        gltf::material::AlphaMode::Mask => {
            let cutoff = material.alpha_cutoff().unwrap_or(0.5);
            if (cutoff - 0.5).abs() > 1e-6 {
                return Err(format!(
                    "材质 `{name}` 的 alphaCutoff = {cutoff}，模型网格通道固定按 0.5 裁剪"
                ));
            }
            true
        }
        gltf::material::AlphaMode::Blend => {
            return Err(format!(
                "材质 `{name}` 使用 BLEND 混合；模型网格只支持 OPAQUE 或 0.5 阈值的 MASK"
            ));
        }
    };
    let base_color_factor = pbr.base_color_factor();
    let emissive_factor = material.emissive_factor();
    let normal_scale = normal_texture.as_ref().map_or(1.0, |t| t.scale());
    let occlusion_strength = occlusion_texture.as_ref().map_or(1.0, |t| t.strength());
    let (metallic_factor, roughness_factor) = (pbr.metallic_factor(), pbr.roughness_factor());
    if !base_color_factor.into_iter().all(unit)
        || !emissive_factor.into_iter().all(unit)
        || !unit(metallic_factor)
        || !unit(roughness_factor)
        || !unit(occlusion_strength)
        || !(normal_scale.is_finite() && normal_scale >= 0.0)
    {
        return Err(format!("材质 `{name}` 的 glTF 因子超出规范范围"));
    }
    if !textured && agreed.iter().any(|a| a == name) {
        // Validate preview values, but do not multiply them into a named game set.
        return Ok(MeshMaterial::named(name));
    }
    Ok(MeshMaterial {
        name: name.to_owned(),
        source: MaterialSource::Standard(Box::new(StandardMaterial {
            base_color_factor,
            base_color,
            metallic_factor,
            roughness_factor,
            metallic_roughness,
            normal,
            normal_scale,
            occlusion,
            occlusion_strength,
            emissive_factor,
            emissive,
            alpha_mask,
        })),
    })
}
