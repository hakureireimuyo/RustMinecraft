//! Decode once before world creation. Only validated, immutable models reach the hot path.
use super::*;
use crate::binary::Reader;
use std::{collections::HashMap, sync::OnceLock};
mod placement;

pub const MAX_MODEL_BYTES: usize = 8 * 1024 * 1024;
const BUILTIN: &[u8] = include_bytes!("../../../../assets/models/blocks.mcmodel");
struct Catalog {
    models: Vec<Model>,
    meshes: MeshLibrary,
}

#[derive(Debug, Default)]
pub struct MeshLibrary {
    pub materials: Vec<String>,
    pub triangles: Vec<MeshTriangle>,
}

#[derive(Debug)]
pub struct MeshTriangle {
    pub node: u8,
    pub material: u32,
    pub corners: [[f32; 5]; 3],
}

static MODELS: OnceLock<Catalog> = OnceLock::new();

pub fn install_models(bytes: &[u8]) -> Result<(), String> {
    MODELS
        .set(decode(bytes)?)
        .map_err(|_| "模型库已经初始化，请重新启动游戏".to_owned())
}

pub fn validate_models(bytes: &[u8]) -> Result<(), String> {
    decode(bytes).map(|_| ())
}

fn library() -> &'static Catalog {
    // Terrain-only tools and unit tests use the very same published asset without filesystem I/O.
    MODELS.get_or_init(|| decode(BUILTIN).expect("invalid bundled MCMD"))
}

pub fn mesh_library() -> &'static MeshLibrary {
    &library().meshes
}

pub(super) fn model(state: StateId) -> &'static Model {
    &library().models[state.slot()]
}

fn string<'a>(r: &mut Reader<'a>) -> Result<&'a str, String> {
    let len = usize::from(r.u8()?);
    std::str::from_utf8(r.take(len)?).map_err(|_| "模型名称不是 UTF-8".into())
}

fn flag(r: &mut Reader) -> Result<bool, String> {
    match r.u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err("未知的模型标志位".into()),
    }
}

fn bounds(r: &mut Reader, cells: [u8; 3]) -> Result<Bounds, String> {
    let min = [r.u8()?, r.u8()?, r.u8()?];
    let max = [r.u8()?, r.u8()?, r.u8()?];
    if !(0..3).all(|i| min[i] < max[i] && max[i] <= 16 * cells[i]) {
        return Err(format!("方盒越界或为空 {min:?}..{max:?}"));
    }
    Ok(Bounds { min, max })
}

type Origins<'a> = HashMap<&'a str, (Option<u8>, [f32; 3])>;
fn owner(r: &mut Reader, origins: &Origins) -> Result<(Option<u8>, [f32; 3]), String> {
    let name = string(r)?;
    origins
        .get(name)
        .copied()
        .ok_or_else(|| format!("绑定目标 `{name}` 不存在"))
}

fn shape(r: &mut Reader, origins: &Origins, count: u8, cells: [u8; 3]) -> Result<Shape, String> {
    if count > 64 {
        return Err("碰撞或选取框超过 64 个".into());
    }
    let mut boxes = Vec::with_capacity(count.into());
    for _ in 0..count {
        owner(r, origins)?; // Static boxes are already baked into the definition's coordinate space.
        boxes.push(bounds(r, cells)?);
    }
    Ok(match boxes.as_slice() {
        [] => Shape::Empty,
        [Bounds::FULL] => Shape::FullCube,
        [b] => Shape::Box(*b),
        _ => Shape::Compound(boxes.into_boxed_slice()),
    })
}

fn light(r: &mut Reader, origins: &Origins, cells: [u8; 3]) -> Result<PointLight, String> {
    let name = identifier(r)?;
    let (node, mut position) = owner(r, origins)?;
    for v in &mut position {
        *v += r.f32()?;
    }
    let linear_rgb = [r.f32()?, r.f32()?, r.f32()?];
    let intensity = r.f32()?;
    let source_radius = r.f32()?;
    let range = r.f32()?;
    let casts_shadows = flag(r)?;
    if !(0..3).all(|i| (0.0..=f32::from(cells[i])).contains(&position[i]))
        || !linear_rgb.into_iter().all(|v| (0.0..=1.0).contains(&v))
        || !(0.0..=10000.).contains(&intensity)
        || !(range > 0. && range <= 16.)
        || !(0.0..=range).contains(&source_radius)
    {
        return Err("点光源位置、颜色、能量、范围或半径无效".into());
    }
    Ok(PointLight {
        name: name.into(),
        node,
        position,
        linear_rgb,
        intensity,
        source_radius,
        range,
        casts_shadows,
    })
}

fn optics(state: StateId) -> (AlphaMode, Medium) {
    match state.block() {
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

fn triangle(
    r: &mut Reader,
    meshes: &mut MeshLibrary,
    node: u8,
    cells: [u8; 3],
) -> Result<(), String> {
    let name = string(r)?;
    if name.trim().is_empty() {
        return Err("UV 网格缺少材质名".into());
    }
    let material = if let Some(i) = meshes.materials.iter().position(|s| s == name) {
        i
    } else {
        if meshes.materials.len() >= 128 {
            return Err("网格材质超过 128 套".into());
        }
        meshes.materials.push(name.to_owned());
        meshes.materials.len() - 1
    };
    let mut corners = [[0.; 5]; 3];
    for v in &mut corners {
        for value in &mut *v {
            *value = r.f32()?;
        }
        if !v.iter().all(|x| x.is_finite())
            || v[3].abs().max(v[4].abs()) > 4096.
            || !(0..3).all(|i| (0.0..=f32::from(cells[i])).contains(&v[i]))
        {
            return Err("网格顶点或 UV 越界".into());
        }
    }
    let [a, b, c] = corners;
    let cross = |i: usize, j: usize| {
        let ab = |i: usize| f64::from(b[i]) - f64::from(a[i]);
        let ac = |i: usize| f64::from(c[i]) - f64::from(a[i]);
        ab(i) * ac(j) - ab(j) * ac(i)
    };
    if cross(0, 1).powi(2) + cross(1, 2).powi(2) + cross(2, 0).powi(2) <= 1e-16
        || cross(3, 4).abs() <= 1e-10
    {
        return Err("退化的三角形或 UV 面".into());
    }
    meshes.triangles.push(MeshTriangle {
        node,
        material: material as u32,
        corners,
    });
    Ok(())
}

fn identifier<'a>(r: &mut Reader<'a>) -> Result<&'a str, String> {
    let name = string(r)?;
    if !(1..=63).contains(&name.len())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    {
        return Err(format!("无效的程序控制 ID `{name}`"));
    }
    Ok(name)
}

struct Definition {
    base: Model,
    alternate: Placement,
}

fn record(r: &mut Reader, state: StateId, meshes: &mut MeshLibrary) -> Result<Definition, String> {
    let first = meshes.triangles.len();
    let cells = [r.u8()?, r.u8()?, r.u8()?];
    // Changing an existing footprint would reinterpret saved references in other sections.
    let registered = match state.block() {
        DOOR => [1, 2, 1],
        BENCH => [2, 1, 1],
        _ => [1; 3],
    };
    if cells != registered {
        return Err(format!(
            "占格应为 {registered:?}，收到 {cells:?}，请检查 Blender 占格声明"
        ));
    }
    let (np, nc, ns, nl) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
    if np > 64 || nl > 16 {
        return Err("节点或光源数量越界".into());
    }
    let mut origins = HashMap::from([("", (None, [0.5; 3]))]);
    let mut alternate = Placement::default();
    let alternate_pose = matches!(
        state.properties(),
        Properties::Slab { .. } | Properties::Mounted { .. }
    );
    let geometry = if np == 0 {
        if alternate_pose || state.facing().is_some() {
            return Err("该方块需要网格 + UV 和放置变换".into());
        }
        origins.insert("body", (None, [0.5; 3]));
        Geometry::Cube
    } else {
        if state.model_mode() == "cube" {
            return Err("专用透光材质需要默认立方体".into());
        }
        let shift = [r.f32()?, r.f32()?, r.f32()?];
        let tilt = r.f32()?;
        if !shift.iter().all(|v| (-16.0..=16.).contains(v))
            || !tilt.is_finite()
            || tilt.abs() > std::f32::consts::FRAC_PI_2 + 1e-6
            || (!alternate_pose && (shift != [0.; 3] || tilt != 0.))
        {
            return Err("无效或未注册的放置变换".into());
        }
        alternate = Placement::tilted(shift, tilt);
        let mut nodes = Vec::with_capacity(np.into());
        for node in 0..np {
            let name = identifier(r)?;
            let pivot = [r.f32()?, r.f32()?, r.f32()?];
            if !pivot.iter().all(|v| (-15.0..=30.).contains(v))
                || origins.insert(name, (Some(node), pivot)).is_some()
            {
                return Err(format!("节点 `{name}` 重复或原点越界"));
            }
            let start = meshes.triangles.len();
            let count = usize::from(r.u16()?);
            if count == 0 || start - first + count > 2048 {
                return Err("三角形数量越界".into());
            }
            for _ in 0..count {
                triangle(r, meshes, node, cells)?;
            }
            nodes.push(MeshNode {
                name: name.into(),
                pivot,
                triangles: start as u32..meshes.triangles.len() as u32,
            });
        }
        Geometry::Mesh(nodes.into())
    };
    let collision = shape(r, &origins, nc, cells)?;
    let selection = if ns == 255 {
        None
    } else {
        Some(shape(r, &origins, ns, cells)?)
    };
    let mut lights: Vec<PointLight> = Vec::with_capacity(nl.into());
    for _ in 0..nl {
        let lamp = light(r, &origins, cells)?;
        if lights.iter().any(|l| l.name == lamp.name) {
            return Err(format!("重复光源 ID {}", lamp.name));
        }
        lights.push(lamp);
    }
    let (alpha, medium) = optics(state);
    Ok(Definition {
        alternate,
        base: Model {
            geometry,
            collision,
            selection,
            cells,
            members: Box::default(),
            alpha,
            medium,
            lights: lights.into(),
            powered: true,
            placement: Placement::default(),
            solid_box: None,
        },
    })
}

fn decode(bytes: &[u8]) -> Result<Catalog, String> {
    let mut meshes = MeshLibrary::default();
    if bytes.len() > MAX_MODEL_BYTES {
        return Err("模型库超过 8 MiB".into());
    }
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"MCMD" || r.u16()? != 2 || r.u16()? != 0 {
        return Err("需要 MCMD v2 模型库，请用新版 Blender 插件重新导出".into());
    }
    let count = usize::from(r.u16()?);
    if count
        != (0..INFO.len() as u16)
            .filter(|&id| StateId::default_for(id).unwrap().model_mode() != "procedural")
            .count()
    {
        return Err("方块数不匹配，请更新名单并重新发布模型库".into());
    }
    let mut records = HashMap::with_capacity(count);
    for _ in 0..count {
        let key = string(&mut r)?;
        let state = id_named(key)
            .and_then(StateId::default_for)
            .filter(|s| s.model_mode() != "procedural")
            .ok_or_else(|| format!("未知或不可建模的方块 `{key}`"))?;
        if records.contains_key(&state.block()) {
            return Err(format!("重复方块 `{key}`"));
        }
        let model = record(&mut r, state, &mut meshes).map_err(|e| format!("{key}: {e}"))?;
        records.insert(state.block(), model);
    }
    r.finish()?;
    let models = StateId::all()
        .map(|state| {
            let id = state.block();
            if state.model_mode() == "procedural" || state.member_offset().is_some() {
                let (alpha, medium) = optics(state);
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
            let definition = records
                .get(&id)
                .ok_or_else(|| format!("缺少方块 {}", INFO[id as usize].name))?;
            definition
                .resolve(state, &meshes)
                .map_err(|e| format!("{}: {e}", state.key()))
        })
        .collect::<Result<_, String>>()?;
    Ok(Catalog { models, meshes })
}

#[cfg(test)]
mod tests;
