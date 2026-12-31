use content::block;
use grid::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use std::collections::BTreeSet;
use terrain::surface::{SolidSpan, Surface, SurfaceChunk};
use vegetation_core::{PlantSource, Species, SurfaceKey, VegetationSource, WorldRect, WorldXZ};

const SEED: u32 = 42;
const GROUND: u16 = 120;

// 四页共用一片花田，西侧裸岩，南侧草面上方有石块。
fn page_at(pos: ChunkPos) -> SurfaceChunk {
    let mut page = SurfaceChunk::new();
    let (ox, oz) = pos.origin();
    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            let ground = SolidSpan {
                start: 0,
                end: GROUND,
                base: block::STONE,
                surface: if ox + (x as i32) < 1016 {
                    Surface::Bare
                } else {
                    Surface::Grass
                },
            };
            if oz + z as i32 >= 1032 {
                page.push_column(&[
                    ground,
                    SolidSpan {
                        start: GROUND,
                        end: GROUND + 1,
                        base: block::STONE,
                        surface: Surface::Bare,
                    },
                ]);
            } else {
                page.push_column(&[ground]);
            }
        }
    }
    page
}

fn run(inspect: bool) -> Result<(), String> {
    let source = PlantSource::fixture(SEED);
    let ground = SurfaceKey::ground();
    let bounds = WorldRect::new(1008., 1008., 1040., 1040.);
    let whole = source.instances_in(ground, bounds);
    let mut parts = Vec::new();
    let mut placed = BTreeSet::new();
    if inspect {
        println!("page_x,page_z,candidates,placed");
    }
    for z in [63, 64] {
        for x in [63, 64] {
            let pos = ChunkPos::new(x, z);
            let (ox, oz) = pos.origin();
            let rect = WorldRect::new(ox as f32, oz as f32, (ox + 16) as f32, (oz + 16) as f32);
            let candidates = source.instances_in(ground, rect);
            let mut page = page_at(pos);
            source.populate_page(pos, &mut page, 256);
            let voxels = page
                .plants()
                .ok_or_else(|| format!("{pos:?} 缺少植被记录"))?;
            if inspect {
                println!("{x},{z},{},{}", candidates.len(), voxels.len());
            }
            for p in voxels {
                let location = (ox + i32::from(p.x), p.y, oz + i32::from(p.z), p.id);
                if !placed.insert(location) {
                    return Err(format!("重复落点 {location:?}"));
                }
            }
            parts.extend(candidates);
            page.set_plants(Vec::new());
            source.populate_page(pos, &mut page, 256);
            if page.plants() != Some(&[]) {
                return Err(format!("{pos:?} 已保存的空页重新长出了植株"));
            }
        }
    }
    parts.sort_by_key(|p| p.key);
    let ids: BTreeSet<_> = whole.iter().map(|p| p.key.stable_id()).collect();
    if whole != parts || ids.len() != whole.len() {
        return Err(format!(
            "整片、分页或身份不符：整片 {}，分页 {}，独立身份 {}",
            whole.len(),
            parts.len(),
            ids.len()
        ));
    }
    let expected: BTreeSet<_> = whole
        .iter()
        .filter_map(|p| {
            let [x, z] = p.position.map(|v| v.floor() as i32);
            let id = match p.key.species {
                Species::Lavender => block::LAVENDER,
                Species::Grass => block::SHORT_GRASS,
            };
            (x >= 1016 && z < 1032).then_some((x, GROUND, z, id))
        })
        .collect();
    if expected.is_empty() || expected.len() >= whole.len() || placed != expected {
        return Err(format!(
            "候选 {}，预计落点 {}，实际 {}，首个差异 {:?}",
            whole.len(),
            expected.len(),
            placed.len(),
            expected.symmetric_difference(&placed).next()
        ));
    }
    for (x, z) in [(1030., 950.), (1110., 1070.), (940., 1085.)] {
        if source.sample_point(ground, WorldXZ::new(x, z)).density != 0. {
            return Err(format!("遮罩内仍有植被密度 ({x}, {z})"));
        }
    }
    Ok(())
}

const HELP: &str = "固定花田与地表承载工位
  cargo run -p vegetation -- check
  cargo run -p vegetation -- inspect field";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            run(false)?;
            println!("通过：分页一致、唯一身份、落点、道路水岩遮罩与已存空页");
        }
        [cmd, scene] if cmd == "inspect" && scene == "field" => run(true)?,
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}")),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    run(false).unwrap();
}
