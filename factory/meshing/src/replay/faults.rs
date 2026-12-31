//! 强制丢包、分配失败、迟到与重试。验证发布表、可见几何和分配寿命三个独立量。
use super::*;

fn ready(scene: &Scene, layout: &Layout<Resident>, kind: Kind) -> (Plan, Vec<Packet>) {
    let mut job = Job::new(layout.plan(kind).unwrap());
    let mut work = Work::default();
    while !job.advance(scene, &mut work) {}
    job.finish(&mut work)
}

fn edit(scene: &mut Scene, layout: &mut Layout<Resident>, cells: &[Cell], id: BlockId) {
    scene.edit(cells, id);
    layout.invalidate(affected(cells.iter().copied(), HEIGHT));
}

pub(super) fn check() -> Result<(), String> {
    let mut scene = Scene::flat();
    let mut arena = Arena::new();
    let mut layout = initial(&scene, &mut arena);
    let before = full(&scene);
    let baseline = arena.used();
    let cells = [[8, 6, 8], [24, 6, 8]];
    edit(&mut scene, &mut layout, &cells, block::STONE);
    let (plan, mut incomplete) = ready(&scene, &layout, Kind::Patch);
    incomplete.pop();
    if arena.submit(&mut layout, &plan, incomplete, 1) {
        return Err("缺少一个任务结果却发布成功".into());
    }
    let (_, packets) = ready(&scene, &layout, Kind::Patch);
    arena.fail_on_write = Some(arena.writes + 1);
    if arena.submit(&mut layout, &plan, packets, 2)
        || arena.fail_on_write.is_some()
        || layout.published() != 0
        || layout.dirty().len() != 2
        || arena.used() != baseline + arena.retired()
    {
        return Err("第二包索引分配失败后未完整回退".into());
    }
    compare(&observed(&layout), &before, "分配失败")?;
    arena.reclaim(3);
    if arena.retired() == 0 {
        return Err("失败批次的暂存范围过早回收".into());
    }
    arena.reclaim(4);
    if arena.used() != baseline {
        return Err("重试前泄漏范围".into());
    }
    let (_, packets) = ready(&scene, &layout, Kind::Patch);
    if !arena.submit(&mut layout, &plan, packets, 4) {
        return Err("原批次重试失败".into());
    }
    compare(&observed(&layout), &full(&scene), "重试")?;

    let (old_compact, packed) = ready(&scene, &layout, Kind::Compact);
    edit(&mut scene, &mut layout, &cells, block::AIR);
    let (old_edit, stale) = ready(&scene, &layout, Kind::Patch);
    edit(&mut scene, &mut layout, &cells, block::GLASS);
    let writes = arena.writes;
    if arena.submit(&mut layout, &old_edit, stale, 5) || writes != arena.writes {
        return Err("同段数的过期编辑进入分配器".into());
    }
    let (new, packets) = ready(&scene, &layout, Kind::Patch);
    if !arena.submit(&mut layout, &new, packets, 5) {
        return Err("新代次未发布".into());
    }
    let writes = arena.writes;
    if arena.submit(&mut layout, &old_compact, packed, 6) || writes != arena.writes {
        return Err("迟到的整理结果覆盖新代次".into());
    }
    compare(&observed(&layout), &full(&scene), "旧整理迟到")?;

    let column = [[40, 24, 40], [40, 40, 40], [40, 56, 40]];
    for (frame, positions, id) in [
        (7, &column[..], block::STONE),
        (8, &column[1..2], block::AIR),
        (9, &column[0..1], block::AIR),
        (10, &column[2..3], block::AIR),
    ] {
        arena.reclaim(frame);
        edit(&mut scene, &mut layout, positions, id);
        let (plan, packets) = ready(&scene, &layout, Kind::Patch);
        if packets.len() != 1 || !arena.submit(&mut layout, &plan, packets, frame) {
            return Err(format!("第 {frame} 帧连续段提交失败"));
        }
        if (arena.retired() > 0) != (frame == 10) {
            return Err(format!("第 {frame} 帧合批范围寿命错误"));
        }
        compare(&observed(&layout), &full(&scene), "部分替换合批范围")?;
    }
    arena.retire(layout.into_items(), 10);
    arena.reclaim(11);
    if arena.used() == 0 {
        return Err("延迟不足两帧".into());
    }
    arena.reclaim(12);
    if arena.used() != 0 {
        return Err("最终回收有泄漏".into());
    }
    Ok(())
}
