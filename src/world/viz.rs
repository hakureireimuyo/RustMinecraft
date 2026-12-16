//! 把一次地形预览导出到 Rerun，用于快速验证生成算法。
//!
//! 只在 `--features rerun` 下编译，入口是 `--preview --rerun`（见 `main.rs`）。
//! 导出内容：
//! - `terrain/surface`：按列采样的地表网格，逐顶点按方块着色，相邻列高差补上断面
//! - `terrain/caves`：洞穴与空岛暴露出的天花板/地板点云
//! - `terrain/heightmap`：俯视高度图，便于跨种子、跨采样步长并排比较
//! - `terrain/summary`：种子、尺寸、耗时、内存等一行摘要
//!
//! 网格采样步长默认跟随 `--generation-step`：生成时没采到的列，可视化也不会补出来。

#![cfg(feature = "rerun")]

use std::path::PathBuf;
use std::time::Instant;

use rerun::{Image, Mesh3D, Points3D, TextDocument, ViewCoordinates};

use crate::preview::Preview;
use crate::world::World;
use crate::world::block::{self, BlockId};
use crate::world::coords::GENERATION_PAGE_X;

pub(crate) enum VizOutput {
    /// 启动 Rerun Viewer 并通过 gRPC 推送（需要 `rerun` 命令在 PATH 中）。
    Spawn,
    /// 只写 `.rrd` 文件，稍后用 `rerun <文件>` 打开。
    Save(PathBuf),
}

/// 把整张预览地图导出到 Rerun。
///
/// `generation_ms` 是调用方统计的 `World::preview` 耗时，仅用于摘要文本。
pub(crate) fn log_preview(
    world: &World,
    seed: u32,
    profile: Preview,
    output: VizOutput,
    mesh_step: Option<usize>,
    generation_ms: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    const APP_ID: &str = "minecraft_terrain";

    let (rec, saved_to) = match output {
        VizOutput::Save(path) => {
            let rec = rerun::RecordingStreamBuilder::new(APP_ID).save(&path)?;
            (rec, Some(path))
        }
        VizOutput::Spawn => match rerun::RecordingStreamBuilder::new(APP_ID).spawn() {
            Ok(rec) => (rec, None),
            Err(err) => {
                let path = PathBuf::from(format!("terrain-{seed}.rrd"));
                eprintln!(
                    "无法启动 Rerun Viewer（{err}）。改为写入 {}；安装查看器可运行 `cargo install rerun-cli --locked`。",
                    path.display()
                );
                let rec = rerun::RecordingStreamBuilder::new(APP_ID).save(&path)?;
                (rec, Some(path))
            }
        },
    };
    let export_started = Instant::now();

    // 预览地图以原点为中心：方块坐标范围是 [-blocks/2, blocks/2)。
    let blocks = profile.size.blocks();
    let origin = -blocks / 2;
    // 可视化不能比生成时的采样更细；再向上取 2 的幂，保证采样列正好落在网格单元上。
    let generation = (profile.generation as usize).clamp(1, GENERATION_PAGE_X);
    let step = mesh_step
        .unwrap_or(generation)
        .max(generation)
        .next_power_of_two()
        .min(GENERATION_PAGE_X);
    let grid = (blocks as usize).div_ceil(step);

    let mut heights = vec![0u16; grid * grid];
    let mut tops = vec![block::AIR; grid * grid];
    let mut cave_points: Vec<[f32; 3]> = Vec::new();

    for (&pos, slot) in world.chunks() {
        let (ox, oz) = pos.origin();
        for (lx, lz, _width, spans) in slot.surface().sampled_columns() {
            // 粗导出时只取落在网格单元起点上的列，其余整列跳过。
            if lx % step != 0 || lz % step != 0 {
                continue;
            }
            let wx = ox + lx as i32;
            let wz = oz + lz as i32;
            let gx = (wx - origin) as usize / step;
            let gz = (wz - origin) as usize / step;
            if gx >= grid || gz >= grid {
                continue;
            }
            let cell = gz * grid + gx;

            if let Some(span) = spans.last() {
                heights[cell] = span.end;
                tops[cell] = span.material(span.end - 1);
            }

            // 每列只记录暴露在空气中的天花板/地板，点云就能勾出洞穴和空岛。
            for (i, span) in spans.iter().enumerate() {
                let air_below = if i == 0 {
                    span.start > 0
                } else {
                    spans[i - 1].end < span.start
                };
                if air_below {
                    cave_points.push([wx as f32 + 0.5, span.start as f32, wz as f32 + 0.5]);
                }
                // 最上一层是地表，已经进了网格，不重复画。
                if i + 1 < spans.len() && spans[i + 1].start > span.end {
                    cave_points.push([wx as f32 + 0.5, span.end as f32, wz as f32 + 0.5]);
                }
            }
        }
    }

    let missing = heights.iter().filter(|&&height| height == 0).count();
    if missing > 0 {
        eprintln!("警告: {missing} 个网格单元没有地形数据，检查导出步长是否与生成步长对齐。");
    }

    let (positions, colors, indices) = build_surface_mesh(&heights, &tops, grid, step, origin);
    let vertex_count = positions.len();
    let triangle_count = indices.len();
    let cave_count = cave_points.len();
    let export_ms = export_started.elapsed().as_secs_f64() * 1000.0;

    rec.log_static("world", &ViewCoordinates::RIGHT_HAND_Y_UP())?;
    rec.log_static(
        "terrain/surface",
        &Mesh3D::new(positions)
            .with_vertex_colors(colors)
            .with_triangle_indices(indices),
    )?;

    if cave_count > 0 {
        let color = rerun::Color::from_rgb(150, 150, 150);
        rec.log_static(
            "terrain/caves",
            &Points3D::new(cave_points)
                .with_colors(std::iter::repeat_n(color, cave_count))
                .with_radii([0.45]),
        )?;
    }

    rec.log_static(
        "terrain/heightmap",
        &Image::from_rgb24(
            heightmap_pixels(&heights, &tops),
            [grid as u32, grid as u32],
        ),
    )?;

    let blocks = profile.size.blocks();
    let summary = format!(
        "种子: {seed}\n\
         尺寸: {blocks} × {blocks} 方块（{grid} × {grid} 网格，步长 {step}）\n\
         生成: {generation_ms:.1} ms\n\
         导出: {export_ms:.1} ms\n\
         区块: {} 完整 + {} 表面\n\
         地形内存: {:.1} MiB\n\
         网格: {vertex_count} 顶点 / {triangle_count} 三角形\n\
         洞穴点: {cave_count}",
        world.full_count(),
        world.surface_count(),
        world.memory_bytes() as f64 / (1024.0 * 1024.0),
    );
    rec.log_static("terrain/summary", &TextDocument::new(summary.clone()))?;
    println!("{summary}");
    rec.flush_blocking()?;

    if let Some(path) = saved_to {
        println!(
            "Rerun 数据已写入 {}；运行 `rerun {}` 打开。",
            path.display(),
            path.display()
        );
    } else {
        println!("已把地形推送到 Rerun Viewer。");
    }
    Ok(())
}

/// 生成「高度场 + 断面」网格：每列一个顶面，相邻列更低时补一面竖墙。
fn build_surface_mesh(
    heights: &[u16],
    tops: &[BlockId],
    grid: usize,
    step: usize,
    origin: i32,
) -> (Vec<[f32; 3]>, Vec<rerun::Color>, Vec<[u32; 3]>) {
    let mut positions = Vec::with_capacity(grid * grid * 4);
    let mut colors = Vec::with_capacity(grid * grid * 4);
    let mut indices = Vec::with_capacity(grid * grid * 6);
    let size = step as f32;

    for gz in 0..grid {
        for gx in 0..grid {
            let cell = gz * grid + gx;
            let height = heights[cell];
            if height == 0 {
                continue;
            }
            let x0 = (origin + (gx * step) as i32) as f32;
            let z0 = (origin + (gz * step) as i32) as f32;
            let (x1, z1) = (x0 + size, z0 + size);
            let y = height as f32;
            let top = block_color(tops[cell]);
            push_quad(
                &mut positions,
                &mut colors,
                &mut indices,
                [[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]],
                top,
            );

            let side = shade_rgb(top, 0.72);
            for (dx, dz) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                let nx = gx as i32 + dx;
                let nz = gz as i32 + dz;
                let neighbor = if nx < 0 || nz < 0 || nx >= grid as i32 || nz >= grid as i32 {
                    // 地图边界：一路补到基岩，顺便把有限世界的边界画出来。
                    0
                } else {
                    heights[nz as usize * grid + nx as usize]
                };
                if neighbor >= height {
                    continue;
                }
                let low = neighbor as f32;
                let quad = if dx == 1 {
                    [[x1, low, z0], [x1, low, z1], [x1, y, z1], [x1, y, z0]]
                } else if dx == -1 {
                    [[x0, low, z0], [x0, low, z1], [x0, y, z1], [x0, y, z0]]
                } else if dz == 1 {
                    [[x0, low, z1], [x1, low, z1], [x1, y, z1], [x0, y, z1]]
                } else {
                    [[x0, low, z0], [x1, low, z0], [x1, y, z0], [x0, y, z0]]
                };
                push_quad(&mut positions, &mut colors, &mut indices, quad, side);
            }
        }
    }
    (positions, colors, indices)
}

fn push_quad(
    positions: &mut Vec<[f32; 3]>,
    colors: &mut Vec<rerun::Color>,
    indices: &mut Vec<[u32; 3]>,
    verts: [[f32; 3]; 4],
    rgb: [u8; 3],
) {
    let base = positions.len() as u32;
    positions.extend_from_slice(&verts);
    colors.extend_from_slice(&[rerun::Color::from_rgb(rgb[0], rgb[1], rgb[2]); 4]);
    indices.extend_from_slice(&[[base, base + 1, base + 2], [base, base + 2, base + 3]]);
}

fn heightmap_pixels(heights: &[u16], tops: &[BlockId]) -> Vec<u8> {
    let max = heights.iter().copied().max().unwrap_or(1).max(1) as f32;
    let mut pixels = vec![0u8; heights.len() * 3];
    for (cell, &height) in heights.iter().enumerate() {
        // 高度越低越暗，材质颜色仍然可辨，方便一眼看出山脉和低谷。
        let shade = 0.35 + 0.65 * (height as f32 / max);
        let rgb = shade_rgb(block_color(tops[cell]), shade);
        pixels[cell * 3..cell * 3 + 3].copy_from_slice(&rgb);
    }
    pixels
}

fn block_color(id: BlockId) -> [u8; 3] {
    match id {
        block::GRASS => [104, 168, 76],
        block::DRY_GRASS => [176, 156, 88],
        block::DIRT => [134, 96, 67],
        block::STONE => [128, 128, 128],
        block::JUNGLE_LOG => [86, 63, 40],
        block::OAK_LEAVES => [62, 130, 62],
        block::SAND => [214, 188, 126],
        block::BASALT => [62, 62, 70],
        block::SNOW => [236, 240, 246],
        block::ICE => [156, 202, 224],
        _ => [180, 180, 180],
    }
}

fn shade_rgb(rgb: [u8; 3], factor: f32) -> [u8; 3] {
    rgb.map(|c| (c as f32 * factor).clamp(0.0, 255.0) as u8)
}
