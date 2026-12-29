//! Decode standard glTF 2.0 binaries once before world creation.
//!
//! Gameplay facts (footprint, alternate placements, optics) belong to the registry. A glTF
//! file only supplies geometry, UVs, materials, node origins, interaction boxes and
//! `KHR_lights_punctual` point lights. Only validated, immutable models reach the hot path.
//! A replacement model may change appearance only: footprint, collision, selection, control
//! nodes and bound lights must match the bundled model (or the default cube) state by state.
use super::*;
use glam::{DVec2, DVec3, Mat4, Vec3};
use gltf::json::Extras;
use std::{collections::HashMap, sync::OnceLock};
mod material;
mod placement;
pub use material::{ImageSource, MaterialSource, MeshMaterial, StandardMaterial};

/// The only glTF extension the game interprets; anything else could silently change results.
const SUPPORTED_EXTENSIONS: &[&str] = &["KHR_lights_punctual"];

pub const MAX_MODEL_BYTES: usize = 8 * 1024 * 1024;
const MAX_NODES: usize = 64;
const MAX_BOXES: usize = 64;
const MAX_LIGHTS: usize = 16;
const MAX_TRIANGLES: usize = 2048;
const MAX_MATERIALS: usize = 128;

/// Bundled defaults. The asset database may replace any of them at startup; blocks without
/// a model are default cubes.
const BUILTIN: &[(&str, &[u8])] = &[
    ("glowstone", include_bytes!("../../models/glowstone.glb")),
    ("stone_slab", include_bytes!("../../models/stone_slab.glb")),
    ("torch", include_bytes!("../../models/torch.glb")),
    ("furnace", include_bytes!("../../models/furnace.glb")),
    ("door", include_bytes!("../../models/door.glb")),
    ("bench", include_bytes!("../../models/bench.glb")),
];

/// A checked, unpublished catalog. The host can compile its slots without touching `MODELS`.
pub struct Catalog {
    models: Vec<Model>,
    meshes: MeshLibrary,
}

#[derive(Debug, Default)]
pub struct MeshLibrary {
    pub materials: Vec<MeshMaterial>,
    pub triangles: Vec<MeshTriangle>,
}

#[derive(Debug)]
pub struct MeshTriangle {
    pub node: u8,
    pub material: u32,
    /// Model-space XYZ (minimum corner of the root cell is the origin) and top-left UV.
    pub corners: [[f32; 5]; 3],
}

static MODELS: OnceLock<Catalog> = OnceLock::new();

/// Install the bundled models with `overrides` (block name, `.glb` bytes) replacing them.
/// Must run before anything queries a model; the catalog is immutable afterwards.
pub fn install_models(overrides: &[(&str, &[u8])]) -> Result<(), String> {
    Catalog::prepare(overrides)?.install()
}

pub fn validate_models(overrides: &[(&str, &[u8])]) -> Result<(), String> {
    Catalog::prepare(overrides).map(|_| ())
}

impl Catalog {
    pub fn prepare(overrides: &[(&str, &[u8])]) -> Result<Self, String> {
        build_checked(overrides)
    }

    pub fn materials(&self) -> &[MeshMaterial] {
        &self.meshes.materials
    }

    /// Publish exactly the catalog whose material indices were compiled by the host.
    pub fn install(self) -> Result<(), String> {
        MODELS.set(self).map_err(|_| {
            "模型库已经初始化（内置目录已被读取），请在任何模型查询前安装资源包模型".to_owned()
        })
    }
}

/// Check one standard `.glb` against the registered rules of `block`.
pub fn validate_glb_for_block(block: &str, glb: &[u8]) -> Result<(), String> {
    validate_models(&[(block, glb)])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlbImage {
    Uri(String),
    EmbeddedPng(Vec<u8>),
}

/// Extract declared image sources from a `.glb` so the host can resolve relative URIs and decode PNGs.
pub fn inspect_glb_images(glb: &[u8]) -> Result<Vec<GlbImage>, String> {
    if glb.len() > MAX_MODEL_BYTES {
        return Err("模型超过 8 MiB".into());
    }
    let parsed = gltf::Gltf::from_slice(glb)
        .map_err(|e| format!("不是有效的 glTF 2.0 二进制（.glb）: {e}"))?;
    let blob = parsed.blob.as_deref().unwrap_or(&[]);
    let mut images = Vec::new();
    for image in parsed.document.images() {
        match image.source() {
            gltf::image::Source::Uri { uri, mime_type } => {
                if let Some(mime) = mime_type
                    && mime != "image/png"
                {
                    return Err(format!("不支持的图片 MIME 类型 `{mime}`，只允许 image/png"));
                }
                images.push(GlbImage::Uri(uri.to_owned()));
            }
            gltf::image::Source::View { view, mime_type } => {
                if mime_type != "image/png" {
                    return Err(format!(
                        "内嵌图片 MIME 类型 `{mime_type}` 不受支持，只允许 image/png"
                    ));
                }
                let start = view.offset();
                let end = start
                    .checked_add(view.length())
                    .filter(|&e| e <= blob.len())
                    .ok_or_else(|| "内嵌图片 bufferView 越界".to_owned())?;
                images.push(GlbImage::EmbeddedPng(blob[start..end].to_vec()));
            }
        }
    }
    Ok(images)
}

fn library() -> &'static Catalog {
    // Terrain-only tools and unit tests use the very same bundled models without I/O.
    MODELS.get_or_init(|| build(&[]).expect("invalid bundled glTF models"))
}

pub fn mesh_library() -> &'static MeshLibrary {
    &library().meshes
}

pub(super) fn model(state: StateId) -> &'static Model {
    &library().models[state.slot()]
}

pub(super) fn optics(id: BlockId) -> (AlphaMode, Medium) {
    match id {
        AIR | TORCH | DOOR | BENCH => (AlphaMode::Opaque, Medium::Clear),
        WATER => (AlphaMode::Blend, Medium::Water),
        SHORT_GRASS | LAVENDER => (AlphaMode::Mask, Medium::Clear),
        OAK_LEAVES => (AlphaMode::Mask, Medium::Foliage),
        ICE => (AlphaMode::Blend, Medium::Ice),
        GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Clear)),
        RED_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Red)),
        GREEN_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Green)),
        BLUE_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Blue)),
        _ => (AlphaMode::Opaque, Medium::Solid),
    }
}

/// Second registered pose, authored once in the base model. Wall mounts are made against the
/// north wall and turned around the vertical axis; slabs move up half a block.
#[allow(clippy::excessive_precision)]
fn alternate_placement(id: BlockId) -> Placement {
    match id {
        STONE_SLAB => Placement::tilted(Vec3::new(0., 8., 0.), 0.),
        TORCH => Placement::tilted(
            Vec3::new(0., 0.243_243_247_270_584_1, -4.459_459_304_809_57),
            0.330_297_350_883_483_9,
        ),
        _ => Placement::default(),
    }
}

fn identifier(name: &str) -> Result<&str, String> {
    if !(1..=63).contains(&name.len())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    {
        return Err(format!(
            "节点名 `{name}` 无效，程序控制 ID 只允许 1–63 个 ASCII 字母、数字、下划线、点或短横线"
        ));
    }
    Ok(name)
}

fn shape(boxes: Vec<Bounds>) -> Shape {
    match boxes.as_slice() {
        [] => Shape::Empty,
        [Bounds::FULL] => Shape::FullCube,
        [b] => Shape::Box(*b),
        _ => Shape::Compound(boxes.into_boxed_slice()),
    }
}

fn extra(raw: &Extras, key: &str) -> Result<Option<serde_json::Value>, String> {
    let Some(raw) = raw else { return Ok(None) };
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(raw.get()).map_err(|e| format!("extras 不是 JSON 对象: {e}"))?;
    Ok(map.get(key).cloned())
}

struct Definition {
    base: Model,
    alternate: Placement,
}

/// Everything read from one document, still in model space.
struct Parse<'a> {
    blob: Option<&'a [u8]>,
    /// Texture-less material names that keep the named-set meaning for this block.
    agreed: &'a [String],
    cells: [u8; 3],
    nodes: Vec<MeshNode>,
    collision: Vec<Bounds>,
    selection: Vec<Bounds>,
    lights: Vec<PointLight>,
    first_triangle: usize,
}

impl Parse<'_> {
    fn primitives(
        &self,
        node: &gltf::Node,
        transform: Mat4,
        mut visit: impl FnMut(&gltf::Material<'_>, [[f32; 5]; 3]) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(mesh) = node.mesh() else {
            return Ok(());
        };
        let flip = transform.determinant() < 0.;
        for primitive in mesh.primitives() {
            if primitive.mode() != gltf::mesh::Mode::Triangles {
                return Err("只接受三角形图元，请在导出时三角化".into());
            }
            let reader = primitive.reader(|_| self.blob);
            let positions: Vec<[f32; 3]> = reader
                .read_positions()
                .ok_or("图元缺少 POSITION")?
                .collect();
            let uvs: Vec<[f32; 2]> = match reader.read_tex_coords(0) {
                Some(uv) => uv.into_f32().collect(),
                None => vec![[0.; 2]; positions.len()],
            };
            if uvs.len() != positions.len() {
                return Err("TEXCOORD_0 与 POSITION 数量不一致".into());
            }
            let indices: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            if indices.len() % 3 != 0 {
                return Err("三角形索引数量不是 3 的倍数".into());
            }
            let material = primitive.material();
            for tri in indices.chunks_exact(3) {
                let mut corners = [[0.; 5]; 3];
                for (corner, &index) in corners.iter_mut().zip(tri) {
                    let i = index as usize;
                    let p = positions.get(i).ok_or("顶点索引越界")?;
                    let world = transform.transform_point3(Vec3::from_array(*p));
                    *corner = [world.x, world.y, world.z, uvs[i][0], uvs[i][1]];
                }
                if flip {
                    corners.swap(1, 2);
                }
                visit(&material, corners)?;
            }
        }
        Ok(())
    }

    fn bounds(&self, node: &gltf::Node, transform: Mat4) -> Result<Bounds, String> {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        self.primitives(node, transform, |_, corners| {
            for [x, y, z, ..] in corners {
                lo = lo.min(Vec3::new(x, y, z));
                hi = hi.max(Vec3::new(x, y, z));
            }
            Ok(())
        })?;
        let (lo, hi) = (lo * 16., hi * 16.);
        let snapped = |v: Vec3| (v - v.round()).abs().max_element() <= 1e-3;
        let max = Vec3::from_array(self.cells.map(|c| f32::from(c) * 16.));
        if !lo.is_finite() || !snapped(lo) || !snapped(hi) {
            return Err(format!(
                "交互框 `{}` 为空或未对齐 1/16 格",
                node.name().unwrap_or_default()
            ));
        }
        let (lo, hi) = (lo.round(), hi.round());
        if !lo.cmpge(Vec3::ZERO).all() || !hi.cmple(max).all() || !lo.cmplt(hi).all() {
            return Err(format!(
                "交互框 `{}` 越出占格或厚度为零",
                node.name().unwrap_or_default()
            ));
        }
        Ok(Bounds {
            min: lo.to_array().map(|v| v as u8),
            max: hi.to_array().map(|v| v as u8),
        })
    }

    fn walk(
        &mut self,
        node: gltf::Node,
        parent: Mat4,
        owner: Option<u8>,
        meshes: &mut MeshLibrary,
    ) -> Result<(), String> {
        let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let name = node.name().unwrap_or_default();
        let mut owner = owner;
        if name.starts_with("collision") || name.starts_with("selection") {
            if node.mesh().is_some() {
                let b = self.bounds(&node, transform)?;
                let boxes = if name.starts_with("collision") {
                    &mut self.collision
                } else {
                    &mut self.selection
                };
                if boxes.len() >= MAX_BOXES {
                    return Err("每类交互框最多 64 个".into());
                }
                boxes.push(b);
            }
        } else if node.mesh().is_some() {
            let name = identifier(name)?;
            if self.nodes.len() >= MAX_NODES || self.nodes.iter().any(|n| n.name == name) {
                return Err(format!("网格节点 `{name}` 重复或节点超过 64 个"));
            }
            let pivot = transform.w_axis.truncate();
            if !pivot.cmpge(Vec3::splat(-15.)).all() || !pivot.cmple(Vec3::splat(30.)).all() {
                return Err(format!("节点 `{name}` 原点越界"));
            }
            let index = self.nodes.len() as u8;
            let start = meshes.triangles.len();
            let cells = self.cells;
            let first = self.first_triangle;
            let (blob, agreed) = (self.blob, self.agreed);
            let mut interned: HashMap<Option<usize>, u32> = HashMap::new();
            self.primitives(&node, transform, |material, corners| {
                if meshes.triangles.len() - first >= MAX_TRIANGLES {
                    return Err("单个模型最多 2048 个三角形".into());
                }
                let slot = match interned.get(&material.index()) {
                    Some(&slot) => slot,
                    None => {
                        let slot = intern(meshes, material::convert(material, blob, agreed)?)?;
                        interned.insert(material.index(), slot);
                        slot
                    }
                };
                push_triangle(meshes, index, slot, corners, cells)
            })?;
            if meshes.triangles.len() == start {
                return Err(format!("网格节点 `{name}` 没有三角形"));
            }
            self.nodes.push(MeshNode {
                name: name.into(),
                pivot,
                triangles: start as u32..meshes.triangles.len() as u32,
            });
            owner = Some(index);
        }
        if let Some(light) = node.light() {
            self.light(&node, &light, transform, owner)?;
        }
        for child in node.children() {
            self.walk(child, transform, owner, meshes)?;
        }
        Ok(())
    }

    fn light(
        &mut self,
        node: &gltf::Node,
        light: &gltf::khr_lights_punctual::Light,
        transform: Mat4,
        owner: Option<u8>,
    ) -> Result<(), String> {
        if !matches!(light.kind(), gltf::khr_lights_punctual::Kind::Point) {
            return Err("只接受 KHR_lights_punctual 点光源".into());
        }
        let name = identifier(node.name().or(light.name()).unwrap_or_default())?;
        if self.lights.len() >= MAX_LIGHTS || self.lights.iter().any(|l| &*l.name == name) {
            return Err(format!("光源 `{name}` 重复或超过 16 盏"));
        }
        let lookup = |key| -> Result<Option<serde_json::Value>, String> {
            Ok(match extra(light.extras(), key)? {
                Some(v) => Some(v),
                None => extra(node.extras(), key)?,
            })
        };
        let source_radius = match lookup("source_radius")? {
            Some(v) => v.as_f64().ok_or("source_radius 需要数字")? as f32,
            None => 0.1,
        };
        let casts_shadows = match lookup("casts_shadows")? {
            Some(v) => v.as_bool().ok_or("casts_shadows 需要布尔值")?,
            None => true,
        };
        let position = transform.w_axis.truncate();
        let linear_rgb = Vec3::from_array(light.color());
        let intensity = light.intensity();
        let range = light
            .range()
            .ok_or("点光源需要有限的 range（不超过 16 格）")?;
        let max_cells = Vec3::from_array(self.cells.map(f32::from));
        if !position.cmpge(Vec3::ZERO).all()
            || !position.cmple(max_cells).all()
            || !linear_rgb.cmpge(Vec3::ZERO).all()
            || !linear_rgb.cmple(Vec3::ONE).all()
            || !(0.0..=10000.).contains(&intensity)
            || !(range > 0. && range <= 16.)
            || !(0.0..=range).contains(&source_radius)
        {
            return Err(format!(
                "点光源 `{name}` 的位置、颜色、强度、范围或半径无效"
            ));
        }
        self.lights.push(PointLight {
            name: name.into(),
            node: owner,
            position,
            linear_rgb,
            intensity,
            source_radius,
            range,
            casts_shadows,
        });
        Ok(())
    }
}

/// Share a slot only between identical descriptions; equal names alone never merge.
fn intern(meshes: &mut MeshLibrary, material: MeshMaterial) -> Result<u32, String> {
    if let Some(i) = meshes.materials.iter().position(|m| *m == material) {
        return Ok(i as u32);
    }
    if meshes.materials.len() >= MAX_MATERIALS {
        return Err("网格材质超过 128 套".into());
    }
    meshes.materials.push(material);
    Ok((meshes.materials.len() - 1) as u32)
}

fn push_triangle(
    meshes: &mut MeshLibrary,
    node: u8,
    material: u32,
    corners: [[f32; 5]; 3],
    cells: [u8; 3],
) -> Result<(), String> {
    let max = Vec3::from_array(cells.map(f32::from));
    for v in &corners {
        let p = Vec3::new(v[0], v[1], v[2]);
        if !v.iter().all(|x| x.is_finite())
            || v[3].abs().max(v[4].abs()) > 4096.
            || !p.cmpge(Vec3::splat(-1e-5)).all()
            || !p.cmple(max + 1e-5).all()
        {
            return Err("网格顶点越出占格或 UV 越界".into());
        }
    }
    let [a, b, c] = corners;
    let pos = |[x, y, z, ..]: [f32; 5]| DVec3::new(x.into(), y.into(), z.into());
    let uv = |[.., u, v]: [f32; 5]| DVec2::new(u.into(), v.into());
    let (pa, uv_a) = (pos(a), uv(a));
    if (pos(b) - pa).cross(pos(c) - pa).length_squared() <= 1e-16
        || (uv(b) - uv_a).perp_dot(uv(c) - uv_a).abs() <= 1e-10
    {
        return Err("退化的三角形或 UV 面，请清理重复顶点并展开 UV".into());
    }
    meshes.triangles.push(MeshTriangle {
        node,
        material,
        corners: corners.map(|v| {
            let p = Vec3::new(v[0], v[1], v[2]).clamp(Vec3::ZERO, max);
            [p.x, p.y, p.z, v[3], v[4]]
        }),
    });
    Ok(())
}

fn record(
    bytes: &[u8],
    state: StateId,
    meshes: &mut MeshLibrary,
    agreed: &[String],
) -> Result<Definition, String> {
    if bytes.len() > MAX_MODEL_BYTES {
        return Err("模型超过 8 MiB".into());
    }
    let gltf = gltf::Gltf::from_slice(bytes)
        .map_err(|e| format!("不是有效的 glTF 2.0 二进制（.glb）: {e}"))?;
    if let Some(ext) = gltf
        .document
        .extensions_used()
        .chain(gltf.document.extensions_required())
        .find(|ext| !SUPPORTED_EXTENSIONS.contains(ext))
    {
        return Err(format!(
            "不支持的 glTF 扩展 `{ext}`，只接受 {}；请在导出时关闭该扩展",
            SUPPORTED_EXTENSIONS.join(", ")
        ));
    }
    if gltf
        .document
        .buffers()
        .any(|b| !matches!(b.source(), gltf::buffer::Source::Bin))
    {
        return Err("缓冲必须内嵌在 .glb 的 BIN 块中".into());
    }
    let scene = gltf
        .document
        .default_scene()
        .or_else(|| gltf.document.scenes().next())
        .ok_or("glTF 没有场景")?;
    let mut parse = Parse {
        blob: gltf.blob.as_deref(),
        agreed,
        cells: state.definition().footprint,
        nodes: Vec::new(),
        collision: Vec::new(),
        selection: Vec::new(),
        lights: Vec::new(),
        first_triangle: meshes.triangles.len(),
    };
    for node in scene.nodes() {
        parse.walk(node, Mat4::IDENTITY, None, meshes)?;
    }
    let needs_mesh = state.facing().is_some()
        || matches!(
            state.properties(),
            Properties::Slab { .. } | Properties::Mounted { .. }
        );
    let geometry = if parse.nodes.is_empty() {
        if needs_mesh || parse.cells != [1; 3] {
            return Err("该方块需要带 UV 的网格节点".into());
        }
        Geometry::Cube
    } else {
        if state.model_mode() == "cube" {
            return Err("专用透光材质需要默认立方体，模型不能包含网格".into());
        }
        Geometry::Mesh(parse.nodes.into())
    };
    let selection = (!parse.selection.is_empty()).then(|| shape(parse.selection));
    let (alpha, medium) = optics(state.block());
    Ok(Definition {
        alternate: alternate_placement(state.block()),
        base: Model {
            geometry,
            collision: shape(parse.collision),
            selection,
            cells: parse.cells,
            members: Box::default(),
            alpha,
            medium,
            lights: parse.lights.into(),
            powered: true,
            placement: Placement::default(),
            solid_box: None,
        },
    })
}

fn cube(state: StateId) -> Result<Definition, String> {
    let needs_mesh = state.facing().is_some()
        || matches!(
            state.properties(),
            Properties::Slab { .. } | Properties::Mounted { .. }
        );
    if needs_mesh || state.definition().footprint != [1; 3] {
        return Err("缺少 glTF 模型，请导入该方块的 .glb".into());
    }
    let (alpha, medium) = optics(state.block());
    Ok(Definition {
        alternate: Placement::default(),
        base: Model {
            geometry: Geometry::Cube,
            collision: Shape::FullCube,
            selection: None,
            cells: [1; 3],
            members: Box::default(),
            alpha,
            medium,
            lights: Box::default(),
            powered: true,
            placement: Placement::default(),
            solid_box: None,
        },
    })
}

fn build(overrides: &[(&str, &[u8])]) -> Result<Catalog, String> {
    let mut sources: HashMap<BlockId, &[u8]> = HashMap::new();
    for (i, &(name, bytes)) in BUILTIN.iter().chain(overrides).enumerate() {
        let id = id_named(name)
            .filter(|&id| StateId::default_for(id).unwrap().model_mode() != "procedural")
            .ok_or_else(|| format!("未知或不可建模的方块 `{name}`"))?;
        if i >= BUILTIN.len() && overrides[..i - BUILTIN.len()].iter().any(|o| o.0 == name) {
            return Err(format!("重复方块 `{name}`"));
        }
        sources.insert(id, bytes);
    }
    let mut meshes = MeshLibrary::default();
    let mut records = HashMap::new();
    for id in 0..INFO.len() as BlockId {
        let state = StateId::default_for(id).unwrap();
        if state.model_mode() == "procedural" {
            continue;
        }
        let definition = match sources.get(&id) {
            Some(bytes) => record(bytes, state, &mut meshes, &agreed_named_slots(id)),
            None => cube(state),
        }
        .map_err(|e| format!("{}: {e}", INFO[id as usize].name))?;
        records.insert(id, definition);
    }
    let models = StateId::all()
        .map(|state| {
            let id = state.block();
            if state.model_mode() == "procedural" || state.member_offset().is_some() {
                let (alpha, medium) = optics(id);
                return Ok(Model {
                    geometry: match id {
                        _ if state.member_offset().is_some() => Geometry::Invisible,
                        AIR => Geometry::Invisible,
                        WATER => Geometry::Fluid,
                        _ => Geometry::PlantInstance,
                    },
                    cells: [1; 3],
                    members: Box::default(),
                    collision: Shape::Empty,
                    selection: is_plant(id).then_some(Shape::FullCube),
                    alpha,
                    medium,
                    lights: Box::default(),
                    powered: true,
                    placement: Placement::default(),
                    solid_box: None,
                });
            }
            records[&id]
                .resolve(state, &meshes)
                .map_err(|e| format!("{}: {e}", state.key()))
        })
        .collect::<Result<_, String>>()?;
    Ok(Catalog { models, meshes })
}

/// Material names the bundled model of this block already uses as named game sets.
fn agreed_named_slots(id: BlockId) -> Vec<String> {
    let name = INFO[id as usize].name;
    BUILTIN
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, bytes)| gltf::Gltf::from_slice(bytes).ok())
        .map(|g| {
            g.document
                .materials()
                .filter_map(|m| m.name().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn build_checked(overrides: &[(&str, &[u8])]) -> Result<Catalog, String> {
    let catalog = build(overrides)?;
    if !overrides.is_empty() {
        let baseline = build(&[])?;
        for &(name, _) in overrides {
            check_contract(name, &baseline, &catalog)?;
        }
    }
    Ok(catalog)
}

/// Appearance may change; footprint, interaction shapes, control nodes and bound lights may not.
fn check_contract(name: &str, baseline: &Catalog, candidate: &Catalog) -> Result<(), String> {
    let id = id_named(name).ok_or_else(|| format!("未知方块 `{name}`"))?;
    let node_names = |m: &Model| -> Vec<String> {
        match &m.geometry {
            Geometry::Mesh(nodes) => nodes.iter().map(|n| n.name.clone()).collect(),
            _ => Vec::new(),
        }
    };
    let lights = |m: &Model, nodes: &[String]| {
        let mut v: Vec<(String, Option<String>)> = m
            .lights
            .iter()
            .map(|l| {
                (
                    l.name.to_string(),
                    l.node.map(|i| nodes[i as usize].clone()),
                )
            })
            .collect();
        v.sort();
        v
    };
    for state in StateId::all().filter(|s| s.block() == id && s.member_offset().is_none()) {
        let (old, new) = (
            &baseline.models[state.slot()],
            &candidate.models[state.slot()],
        );
        if old.cells != new.cells {
            return Err(format!("{name}: 替换模型改变了 `{}` 的占格", state.key()));
        }
        if old.collision != new.collision || old.selection() != new.selection() {
            return Err(format!(
                "{name}: 替换模型改变了 `{}` 的碰撞或选取框；资源包只能替换外观，改变交互需另行立项",
                state.key()
            ));
        }
        let (old_nodes, new_nodes) = (node_names(old), node_names(new));
        if let Some(missing) = old_nodes.iter().find(|n| !new_nodes.contains(n)) {
            return Err(format!("{name}: 替换模型缺少程序控制节点 `{missing}`"));
        }
        if lights(old, &old_nodes) != lights(new, &new_nodes) {
            return Err(format!(
                "{name}: 替换模型的绑定灯名称或所属节点与内置约定不一致（期望 {:?}）",
                lights(old, &old_nodes)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
