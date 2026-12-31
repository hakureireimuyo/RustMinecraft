use grid::coords::ChunkPos;
use lod_core::{
    LodLayout,
    demand::PageDisk,
    focal_px,
    tile::{TileKey, TileMetrics, TileSelectionConfig, select_subtree, select_visible_tiles},
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn check_motion(inspect: bool) -> Result<(), String> {
    let start = ChunkPos::new(-2, -1);
    let next = ChunkPos::new(0, 1);
    for (disk, radius) in [(PageDisk::loading(257), 273), (PageDisk::full(96), 160)] {
        // 对照按方块距离枚举整个方形，不使用被测的行区间。
        let reference = |center: ChunkPos| {
            let mut expected = HashSet::new();
            for dz in -18..=18 {
                for dx in -18..=18 {
                    if (dx * dx + dz * dz) * 16 * 16 <= radius * radius {
                        expected.insert(ChunkPos::new(center.x + dx, center.z + dz));
                    }
                }
            }
            expected
        };
        let before = reference(start);
        let after = reference(next);
        let mut bake = Vec::new();
        disk.visit_rings(start, |p| bake.push(p));
        let mut ordered: Vec<_> = before.iter().copied().collect();
        ordered.sort_by_key(|p| {
            let ring = p.x.abs_diff(start.x).max(p.z.abs_diff(start.z));
            (ring, p.z, p.x)
        });
        if bake != ordered {
            return Err(format!(
                "半径 {radius}，预生成页集合或方环顺序与逐页枚举不符"
            ));
        }
        if inspect {
            println!("radius={radius} bake_pages={}", bake.len());
        }
        for (center, previous, expected) in [
            (start, None, before.clone()),
            (
                next,
                Some(start),
                after.difference(&before).copied().collect(),
            ),
            (
                start,
                Some(next),
                before.difference(&after).copied().collect(),
            ),
        ] {
            let mut pages = Vec::new();
            disk.visit_new(center, previous, |p| pages.push(p));
            if pages.len() != expected.len()
                || pages
                    .iter()
                    .any(|p| !expected.contains(p) || !disk.contains(center, *p))
                || !pages
                    .windows(2)
                    .all(|pair| (pair[0].z, pair[0].x) < (pair[1].z, pair[1].x))
            {
                return Err(format!(
                    "半径 {radius}，{previous:?} → {center:?}，期望 {} 页，实际 {} 页，检查页序和重复",
                    expected.len(),
                    pages.len()
                ));
            }
            if inspect {
                println!(
                    "radius={radius} from={previous:?} to={center:?} pages={}",
                    pages.len()
                );
            }
        }
    }
    Ok(())
}

fn run(inspect: bool) -> Result<(), String> {
    check_motion(inspect)?;
    let layout = LodLayout::from_chunk_radii(16, 96);
    let mut current = None;
    for (distance, expected) in [
        (240, 1),
        (257, 1),
        (384, 1),
        (385, 2),
        (255, 2),
        (129, 2),
        (128, 1),
    ] {
        let actual = layout.step_hysteretic_blocks(current, distance as f32);
        if inspect {
            println!("distance={distance} step={actual}");
        }
        if actual != expected {
            return Err(format!(
                "距离 {distance}，上次 {current:?}，期望 {expected}，实际 {actual}"
            ));
        }
        current = Some(actual);
    }

    let mut config =
        TileSelectionConfig::for_view([-32., 24., -32.], 1080., 70f32.to_radians(), 512., 512, 4);
    let root = TileKey::new(1, -1, -1);
    let children = [
        TileKey::new(0, -2, -2),
        TileKey::new(0, -1, -2),
        TileKey::new(0, -2, -1),
        TileKey::new(0, -1, -1),
    ];
    let metrics = TileMetrics {
        min_solid: 0,
        max_solid: 32,
        ..Default::default()
    };
    let mut summaries = HashMap::from([(root, metrics)]);
    let focal = focal_px(config.viewport_height_px, config.vertical_fov_rad);
    for (name, ready, budget, near, expected, missing, rejected) in [
        ("missing", 3, 4, false, vec![root], 1, 0),
        ("budget", 4, 3, false, vec![root], 0, 1),
        ("ready", 4, 4, false, children.to_vec(), 0, 0),
        ("covered", 4, 4, true, vec![], 0, 0),
        ("unloaded", 4, 4, false, children.to_vec(), 0, 0),
    ] {
        for &key in &children[..ready] {
            summaries.insert(key, metrics);
        }
        config.max_tiles = budget;
        config.near_clusters = Arc::new(if near {
            HashSet::from([(-1, -1)])
        } else {
            HashSet::new()
        });
        let full = select_visible_tiles(&config, &summaries);
        let subtree = select_subtree(root, &config, focal, &summaries);
        if inspect {
            println!(
                "{name} leaves={} missing_children={} rejected_budget={}",
                full.leaves.len(),
                full.missing_children,
                full.rejected_budget
            );
        }
        for result in [full, subtree] {
            let mut actual = result.leaves.clone();
            actual.sort_by_key(|key| (key.z, key.x));
            if actual != expected
                || result.missing_children != missing
                || result.rejected_budget != rejected
            {
                return Err(format!("{name} 期望 {expected:?}，实际 {result:?}"));
            }
        }
    }
    Ok(())
}

const HELP: &str = "近远景选档工位
  cargo run -p lod -- check
  cargo run -p lod -- inspect route";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{HELP}"),
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{HELP}"),
        [cmd] if cmd == "check" => {
            run(false)?;
            println!("通过：预生成环序、跨零点增删页、档位滞回、缺页回退、预算及近景接管");
        }
        [cmd, scene] if cmd == "inspect" && scene == "route" => run(true)?,
        _ => return Err(format!("未知命令、场景或参数。\n{HELP}")),
    }
    Ok(())
}

#[test]
fn fixed_scene() {
    run(false).unwrap();
}
