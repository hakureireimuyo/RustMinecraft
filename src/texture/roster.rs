//! 游戏资源库（`materials.sqlite`）中的方块名单增量维护。
//!
//! 材质槽增量维护，模型状态名单是游戏注册表的完整快照。模型资产独立发布。

use crate::assets::pack;
use rusqlite::{Transaction, params};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterReport {
    pub path: PathBuf,
    pub created: bool,
    pub total: usize,
    pub bound: usize,
    pub added: Vec<String>,
    /// 库内存在、但当前游戏注册表未包含的条目（原样保留）。
    pub preserved_unknown: Vec<String>,
}

pub fn default_path() -> PathBuf {
    crate::assets::root().join("pbr").join("materials.sqlite")
}

/// 在目标 SQLite 游戏资源库中无损增量补齐注册方块名单。
pub fn sync(path: &Path, registered_ids: &[&str]) -> Result<RosterReport, String> {
    pack::write_pack(path, |tx, created| {
        sync_roster(tx, path, created, registered_ids)
    })
}

fn sync_roster(
    tx: &Transaction<'_>,
    path: &Path,
    created: bool,
    registered_ids: &[&str],
) -> Result<RosterReport, String> {
    let registered_set: HashSet<&str> = registered_ids.iter().copied().collect();
    tx.execute("DELETE FROM model_roster", [])
        .map_err(|e| format!("{}: 无法刷新模型名单: {e}", path.display()))?;
    use crate::world::block::{self, StateId};
    for state in StateId::roster() {
        tx.execute(
            "INSERT INTO model_roster (state_key, block_id, mode) VALUES (?1, ?2, ?3)",
            params![
                state.key(),
                block::INFO[state.block() as usize].name,
                state.model_mode()
            ],
        )
        .map_err(|e| format!("{}: 写入模型状态 {} 失败: {e}", path.display(), state.key()))?;
    }

    let mut seen = HashSet::new();
    let mut preserved_unknown = Vec::new();
    let mut max_order: i64 = -1;
    {
        let mut stmt = tx
            .prepare("SELECT block_id, sort_order FROM block_roster ORDER BY sort_order, block_id")
            .map_err(|err| format!("{}: 读取 block_roster 失败: {err}", path.display()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|err| format!("{}: 遍历 block_roster 失败: {err}", path.display()))?;
        for row in rows {
            let (id, order) =
                row.map_err(|err| format!("{}: 解析 block_roster 行失败: {err}", path.display()))?;
            let trimmed = id.trim();
            if trimmed.is_empty() {
                return Err(format!("{}: block_roster 含有空 block_id", path.display()));
            }
            seen.insert(trimmed.to_owned());
            max_order = max_order.max(order);
            if !registered_set.contains(trimmed) {
                preserved_unknown.push(trimmed.to_owned());
            }
        }
    }

    let mut added = Vec::new();
    for &raw_id in registered_ids {
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        let is_trans = i64::from(
            crate::world::block::id_named(id).is_some_and(crate::world::block::accepts_opacity),
        );
        if !seen.insert(id.to_owned()) {
            tx.execute(
                "UPDATE block_roster SET translucent = ?1 WHERE block_id = ?2",
                params![is_trans, id],
            )
            .map_err(|err| format!("{}: 更新方块 `{id}` 半透明声明失败: {err}", path.display()))?;
            continue;
        }
        max_order = max_order.checked_add(1).ok_or_else(|| {
            format!(
                "{}: 方块名单排序号已达上限，无法追加 `{id}`",
                path.display()
            )
        })?;
        tx.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material, translucent) VALUES (?1, ?2, 'all', '', ?3)",
            params![id, max_order, is_trans],
        )
        .map_err(|err| format!("{}: 插入方块 `{id}` 失败: {err}", path.display()))?;
        added.push(id.to_owned());
    }

    let total: usize =
        tx.query_row("SELECT COUNT(*) FROM block_roster", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|err| format!("{}: 统计方块总数失败: {err}", path.display()))? as usize;

    let bound: usize = tx
        .query_row(
            "SELECT COUNT(*) FROM block_roster r WHERE
                (r.mode = 'all' AND TRIM(r.all_material) <> '')
                OR (r.mode = 'faces' AND EXISTS (
                    SELECT 1 FROM block_faces f
                    WHERE f.block_id = r.block_id AND TRIM(f.material) <> ''
                ))",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|err| format!("{}: 统计已配对方块数失败: {err}", path.display()))?
        as usize;

    Ok(RosterReport {
        path: path.to_path_buf(),
        created,
        total,
        bound,
        added,
        preserved_unknown,
    })
}

#[cfg(test)]
mod tests;
