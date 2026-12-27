//! Decode once before world creation. Only validated, immutable models reach the hot path.
use super::*;
use crate::binary::Reader;
use std::{collections::HashMap, sync::OnceLock};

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

fn bounds(r: &mut Reader) -> Result<Bounds, String> {
    let min = [r.u8()?, r.u8()?, r.u8()?];
    let max = [r.u8()?, r.u8()?, r.u8()?];
    if !(0..3).all(|i| min[i] < max[i] && max[i] <= 16) {
        return Err(format!("方盒越界或为空 {min:?}..{max:?}"));
    }
    Ok(Bounds { min, max })
}

type Origins<'a> = HashMap<&'a str, [f32; 3]>;
fn owner(r: &mut Reader, origins: &Origins) -> Result<[f32; 3], String> {
    let name = string(r)?;
    origins
        .get(name)
        .copied()
        .ok_or_else(|| format!("绑定目标 `{name}` 不存在"))
}

fn shape(r: &mut Reader, origins: &Origins, count: u8) -> Result<Shape, String> {
    if count > 64 {
        return Err("碰撞或选取框超过 64 个".into());
    }
    let mut boxes = Vec::with_capacity(count.into());
    for _ in 0..count {
        owner(r, origins)?; // Static boxes are already baked into the definition's coordinate space.
        boxes.push(bounds(r)?);
    }
    Ok(match boxes.as_slice() {
        [] => Shape::Empty,
        [Bounds::FULL] => Shape::FullCube,
        [b] => Shape::Box(*b),
        _ => Shape::Compound(boxes.into_boxed_slice()),
    })
}

fn light(r: &mut Reader, origins: &Origins) -> Result<PointLight, String> {
    let mut position = owner(r, origins)?;
    for v in &mut position {
        *v += r.f32()?;
    }
    let linear_rgb = [r.f32()?, r.f32()?, r.f32()?];
    let intensity = r.f32()?;
    let source_radius = r.f32()?;
    let range = r.f32()?;
    let casts_shadows = flag(r)?;
    if !position
        .into_iter()
        .chain(linear_rgb)
        .all(|v| (0.0..=1.0).contains(&v))
        || !(0.0..=10000.).contains(&intensity)
        || !(range > 0. && range <= 16.)
        || !(0.0..=range).contains(&source_radius)
    {
        return Err("点光源位置、颜色、能量、范围或半径无效".into());
    }
    Ok(PointLight {
        position,
        linear_rgb,
        intensity,
        source_radius,
        range,
        casts_shadows,
    })
}

// Gameplay and optical behaviour stay with the block registration. No artist geometry lives here.
fn policy(state: StateId) -> (AlphaMode, Medium, Option<[i32; 3]>) {
    let (alpha, medium) = match state.block() {
        AIR | TORCH => (AlphaMode::Opaque, Medium::Clear),
        WATER => (AlphaMode::Blend, Medium::Water),
        SHORT_GRASS | LAVENDER => (AlphaMode::Mask, Medium::Clear),
        OAK_LEAVES => (AlphaMode::Mask, Medium::Foliage),
        ICE => (AlphaMode::Blend, Medium::Ice),
        GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Clear)),
        RED_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Red)),
        GREEN_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Green)),
        BLUE_STAINED_GLASS => (AlphaMode::Blend, Medium::Glass(GlassTint::Blue)),
        _ => (AlphaMode::Opaque, Medium::Solid),
    };
    let support = match state.block() {
        SHORT_GRASS | LAVENDER => Some([0, -1, 0]),
        TORCH => Some(match state.key().split_once("mount=").unwrap().1 {
            "north]" => [0, 0, -1],
            "south]" => [0, 0, 1],
            "east]" => [1, 0, 0],
            "west]" => [-1, 0, 0],
            "floor]" => [0, -1, 0],
            _ => unreachable!(),
        }),
        _ => None,
    };
    (alpha, medium, support)
}

fn triangle(r: &mut Reader, meshes: &mut MeshLibrary, bounds: Bounds) -> Result<(), String> {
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
            || !(0..3)
                .all(|i| (bounds.min[i] as f32..=bounds.max[i] as f32).contains(&(v[i] * 16.)))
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
        material: material as u32,
        corners,
    });
    Ok(())
}

fn record(r: &mut Reader, state: StateId, meshes: &mut MeshLibrary) -> Result<Model, String> {
    let first = meshes.triangles.len();
    let cells = [r.u8()?, r.u8()?, r.u8()?];
    if cells != [1; 3] {
        return Err(format!("当前注册状态只支持单格，占格声明为 {cells:?}"));
    }
    let (np, nc, ns, nl) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
    if !(1..=64).contains(&np) || nl > 16 {
        return Err("部件或光源数量越界".into());
    }
    let mut origins = HashMap::from([("", [0.; 3])]);
    let mut parts = Vec::with_capacity(np.into());
    for _ in 0..np {
        let name = string(r)?;
        if !(1..=63).contains(&name.len())
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err(format!("部件 ID 无效 `{name}`"));
        }
        let slot = string(r)?;
        let material = id_named(slot).ok_or_else(|| format!("未知材质槽 `{slot}`"))?;
        if material != state.block()
            && StateId::default_for(material).unwrap().model_mode() != "parts"
        {
            return Err(format!("部件不能引用专用渲染材质 `{slot}`"));
        }
        let bounds = bounds(r)?;
        let center = std::array::from_fn(|i| f32::from(bounds.min[i] + bounds.max[i]) / 32.);
        if origins.insert(name, center).is_some() {
            return Err(format!("重复部件 `{name}`"));
        }
        let flags = r.u8()?;
        if flags & !3 != 0 {
            return Err("未知部件标志".into());
        }
        let start = meshes.triangles.len();
        if flags & 2 != 0 {
            let count = usize::from(r.u16()?);
            if count == 0 || start - first + count > 2048 {
                return Err("三角形数量越界".into());
            }
            for _ in 0..count {
                triangle(r, meshes, bounds)?;
            }
        }
        parts.push(Part {
            bounds,
            material,
            fallback_emissive: flags & 1 != 0,
            triangles: start as u32..meshes.triangles.len() as u32,
        });
    }
    let collision = shape(r, &origins, nc)?;
    let selection = if ns == 255 {
        None
    } else {
        Some(shape(r, &origins, ns)?)
    };
    let lights = (0..nl)
        .map(|_| light(r, &origins))
        .collect::<Result<_, _>>()?;
    let (alpha, medium, support_offset) = policy(state);
    Ok(Model {
        geometry: Geometry::Parts(parts.into_boxed_slice()),
        collision,
        selection,
        cells,
        alpha,
        medium,
        support_offset,
        lights,
    })
}

fn ordinary_cube(m: &Model, id: BlockId) -> bool {
    matches!(&m.geometry, Geometry::Parts(p) if p.len() == 1 && p[0].triangles.is_empty()
        && p[0].bounds == Bounds::FULL && p[0].material == id && !p[0].fallback_emissive)
}

fn decode(bytes: &[u8]) -> Result<Catalog, String> {
    let mut meshes = MeshLibrary::default();
    if bytes.len() > MAX_MODEL_BYTES {
        return Err("模型库超过 8 MiB".into());
    }
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"MCMD" || r.u16()? != 1 || r.u16()? != 0 {
        return Err("需要 MCMD v1 模型库，检查魔数、版本和标志".into());
    }
    let count = usize::from(r.u16()?);
    if count
        != StateId::all()
            .filter(|s| s.model_mode() != "procedural")
            .count()
    {
        return Err("状态数不匹配，请更新名单并重新发布完整模型库".into());
    }
    let mut records: Vec<Option<Model>> = StateId::all().map(|_| None).collect();
    let mut cubes = [true; INFO.len()];
    for _ in 0..count {
        let key = string(&mut r)?;
        let state = StateId::from_key(key)
            .filter(|s| s.model_mode() != "procedural")
            .ok_or_else(|| format!("未知或不可建模的状态 `{key}`"))?;
        if records[state.slot()].is_some() {
            return Err(format!("重复状态 `{key}`"));
        }
        let m = record(&mut r, state, &mut meshes).map_err(|e| format!("{key}: {e}"))?;
        let full = ordinary_cube(&m, state.block());
        if !full && state.model_mode() == "cube" {
            return Err(format!("{key} 必须是使用自身材质的完整方块"));
        }
        // A span stores the base block ID. All variants must agree before using greedy meshing.
        cubes[state.block() as usize] &= full;
        records[state.slot()] = Some(m);
    }
    r.finish()?;
    let models = StateId::all()
        .map(|state| {
            let id = state.block();
            if state.model_mode() == "procedural" {
                let (alpha, medium, support_offset) = policy(state);
                let geometry = match id {
                    AIR => Geometry::Invisible,
                    WATER => Geometry::Fluid,
                    _ => Geometry::PlantInstance,
                };
                return Ok(Model {
                    geometry,
                    cells: [1; 3],
                    collision: Shape::Empty,
                    selection: is_plant(id).then_some(Shape::FullCube),
                    alpha,
                    medium,
                    support_offset,
                    lights: Box::default(),
                });
            }
            let mut model = records[state.slot()]
                .take()
                .ok_or_else(|| format!("缺少状态 {}", state.key()))?;
            if cubes[id as usize] {
                model.geometry = Geometry::Cube;
            }
            Ok(model)
        })
        .collect::<Result<_, String>>()?;
    Ok(Catalog { models, meshes })
}

#[cfg(test)]
mod tests;
