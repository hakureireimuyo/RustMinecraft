use super::super::{
    binary::{Reader, Writer},
    scene::Scene,
    source::Algorithm,
    store::GENERATION_SEMANTICS_VERSION,
    terrain::Biome,
};
use super::Result;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Definition {
    Terrain {
        seed: u32,
        algorithm: Algorithm,
        height: u16,
        biome: Option<Biome>,
        persistence: f32,
        wobble: bool,
    },
    Scene {
        name: String,
        content: u32,
        height: u16,
    },
}

fn text(w: &mut Writer, s: &str) -> Result<()> {
    w.u8(s.len().try_into()?);
    w.bytes(s.as_bytes());
    Ok(())
}
fn string<'a>(r: &mut Reader<'a>) -> Result<&'a str> {
    let len = r.u8()? as usize;
    Ok(std::str::from_utf8(r.take(len)?)?)
}

impl Definition {
    pub(super) fn scene(name: &str, height: u16) -> Result<Self> {
        if !crate::units::valid_world_height(height.into()) {
            return Err("非法场景高度".into());
        }
        let scene = Scene::load(name)?;
        scene.validate_height(height)?;
        let mut crc = flate2::Crc::new();
        crc.update(&scene.to_bytes()?);
        Ok(Self::Scene {
            name: name.into(),
            content: crc.sum(),
            height,
        })
    }
    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new(64);
        w.bytes(b"MWDF");
        w.u16(2);
        w.u32(GENERATION_SEMANTICS_VERSION);
        match self {
            Self::Terrain {
                seed,
                algorithm,
                height,
                biome,
                persistence,
                wobble,
            } => {
                w.u8(0);
                w.u32(*seed);
                text(&mut w, algorithm.name())?;
                w.u16(*height);
                text(&mut w, biome.map_or("", |b| b.name()))?;
                w.f32(*persistence);
                w.u8(*wobble as u8);
            }
            Self::Scene {
                name,
                content,
                height,
            } => {
                w.u8(1);
                text(&mut w, name)?;
                w.u32(*content);
                w.u16(*height);
            }
        }
        let data = w.finish();
        if Self::decode(&data)? != *self {
            return Err("世界定义无法无损编码".into());
        }
        Ok(data)
    }
    pub(super) fn decode(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        if r.take(4)? != b"MWDF" || r.u16()? != 2 || r.u32()? != GENERATION_SEMANTICS_VERSION {
            return Err("世界定义或生成语义版本不兼容".into());
        }
        let def = match r.u8()? {
            0 => {
                let seed = r.u32()?;
                let algorithm = Algorithm::named(string(&mut r)?)?;
                let height = r.u16()?;
                let biome = match string(&mut r)? {
                    "" => None,
                    s => Some(Biome::named(s).ok_or("未知群系")?),
                };
                let persistence = r.f32()?;
                let wobble = match r.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err("非法扰动标志".into()),
                };
                if !crate::units::valid_world_height(height.into())
                    || !(0.1..=0.9).contains(&persistence)
                {
                    return Err("非法高度或噪声参数".into());
                }
                Self::Terrain {
                    seed,
                    algorithm,
                    height,
                    biome,
                    persistence,
                    wobble,
                }
            }
            1 => {
                let name = string(&mut r)?;
                let content = r.u32()?;
                let height = r.u16()?;
                let current = Self::scene(name, height)?;
                if current
                    != (Self::Scene {
                        name: name.into(),
                        content,
                        height,
                    })
                {
                    return Err("固定场景内容已变化".into());
                }
                current
            }
            _ => return Err("未知世界类型".into()),
        };
        r.finish()?;
        Ok(def)
    }
}
