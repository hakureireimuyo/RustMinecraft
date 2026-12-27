//! 游戏资源库（`materials.sqlite`）中的方块名单增量维护。
//!
//! 材质槽增量维护，模型状态名单是游戏注册表的完整快照。模型资产独立发布。

use super::schema;
use rusqlite::{Connection, params};
use std::{
    collections::HashSet,
    fs,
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
    crate::assets::root()
        .join("pbr")
        .join(schema::DEFAULT_GAME_DB)
}

/// 在目标 SQLite 游戏资源库中无损增量补齐注册方块名单。
pub fn sync(path: &Path, registered_ids: &[&str]) -> Result<RosterReport, String> {
    let registered_set: HashSet<&str> = registered_ids.iter().copied().collect();
    let exists = path.exists();

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("创建资源库目录失败 {}: {err}", parent.display()))?;
    }

    let mut conn = Connection::open(path)
        .map_err(|err| format!("打开游戏资源库失败 {}: {err}", path.display()))?;
    schema::init_or_verify_writable(&conn, path, "pack")?;

    let tx = conn
        .transaction()
        .map_err(|err| format!("{}: 开启事务失败: {err}", path.display()))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_roster (
        state_key TEXT PRIMARY KEY, block_id TEXT NOT NULL, mode TEXT NOT NULL
    ); DELETE FROM model_roster;",
    )
    .map_err(|e| format!("{}: 无法刷新模型名单: {e}", path.display()))?;
    use crate::world::block::{self, StateId};
    for state in StateId::all().filter(|s| *s != StateId::AIR) {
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
    let mut next_order = max_order + 1;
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
        tx.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material, translucent) VALUES (?1, ?2, 'all', '', ?3)",
            params![id, next_order, is_trans],
        )
        .map_err(|err| format!("{}: 插入方块 `{id}` 失败: {err}", path.display()))?;
        next_order += 1;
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

    tx.commit()
        .map_err(|err| format!("{}: 提交名单同步事务失败: {err}", path.display()))?;

    Ok(RosterReport {
        path: path.to_path_buf(),
        created: !exists,
        total,
        bound,
        added,
        preserved_unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "mc-roster-db-{label}-{}-{}.sqlite",
            std::process::id(),
            getrandom::u32().unwrap_or(0)
        ))
    }

    #[test]
    fn creates_sqlite_roster_from_non_air_blocks_and_stays_idempotent() {
        let path = temp_db_path("create");
        let blocks: Vec<&str> = crate::world::block::material_names().collect();
        assert!(!blocks.contains(&"air"));
        assert!(blocks.contains(&"stone") && blocks.contains(&"grass"));

        let first = sync(&path, &blocks).unwrap();
        assert!(first.created);
        assert_eq!(first.total, blocks.len());
        assert_eq!(first.added.len(), blocks.len());
        assert_eq!(first.bound, 0);
        assert!(first.preserved_unknown.is_empty());
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO model_roster VALUES ('stale', 'stale', 'parts')",
            [],
        )
        .unwrap();

        let second = sync(&path, &blocks).unwrap();
        assert!(!second.created);
        assert_eq!(second.total, blocks.len());
        assert!(second.added.is_empty());
        use crate::world::block::StateId;
        let count: usize = conn
            .query_row("SELECT COUNT(*) FROM model_roster", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, StateId::COUNT - 1);
        for state in StateId::all().filter(|s| *s != StateId::AIR) {
            let mode: String = conn
                .query_row(
                    "SELECT mode FROM model_roster WHERE state_key = ?1",
                    [state.key()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(mode, state.model_mode());
        }
        drop(conn);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn incremental_sync_preserves_existing_bindings_materials_and_unknown_blocks() {
        let path = temp_db_path("preserve");
        {
            let conn = Connection::open(&path).unwrap();
            schema::init_or_verify_writable(&conn, &path, "pack").unwrap();
            conn.execute(
                "INSERT INTO materials (name, resolution) VALUES ('grass_top', 16)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO block_roster (block_id, sort_order, mode, all_material) VALUES ('grass', 0, 'faces', '')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', 'top', 'grass_top')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO block_roster (block_id, sort_order, mode, all_material) VALUES ('custom_ore', 1, 'all', 'ore_mat')",
                [],
            )
            .unwrap();
        }

        let report = sync(&path, &["stone", "grass", "obsidian"]).unwrap();
        assert!(!report.created);
        assert_eq!(report.added, vec!["stone", "obsidian"]);
        assert_eq!(report.total, 4);
        assert_eq!(report.bound, 2);
        assert_eq!(report.preserved_unknown, vec!["custom_ore"]);

        let conn = Connection::open(&path).unwrap();
        let mat_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM materials WHERE name = 'grass_top'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mat_count, 1);
        let grass_top: String = conn
            .query_row(
                "SELECT material FROM block_faces WHERE block_id = 'grass' AND face = 'top'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(grass_top, "grass_top");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn sync_marks_declared_translucent_blocks_and_migrates_legacy_roster_table() {
        let path = temp_db_path("translucent");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('format_version', '1');
                 CREATE TABLE block_roster (
                     block_id TEXT PRIMARY KEY,
                     sort_order INTEGER NOT NULL,
                     mode TEXT NOT NULL DEFAULT 'all',
                     all_material TEXT NOT NULL DEFAULT ''
                 );
                 INSERT INTO block_roster (block_id, sort_order, mode, all_material)
                 VALUES ('oak_leaves', 0, 'all', 'leaf_mat'), ('stone', 1, 'all', 'stone_mat');",
            )
            .unwrap();
        }

        let blocks: Vec<&str> = crate::world::block::material_names().collect();
        assert!(blocks.contains(&"glass"));
        let report = sync(&path, &blocks).unwrap();
        assert!(!report.created);

        let conn = Connection::open(&path).unwrap();
        let flag = |id: &str| -> i64 {
            conn.query_row(
                "SELECT translucent FROM block_roster WHERE block_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(flag("glass"), 1);
        assert_eq!(flag("oak_leaves"), 1);
        assert_eq!(flag("ice"), 1);
        assert_eq!(flag("stone"), 0);
        assert_eq!(flag("grass"), 0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_wrong_schema_version_and_non_sqlite_files() {
        let path = temp_db_path("invalid");
        fs::write(&path, b"not a sqlite file").unwrap();
        assert!(sync(&path, &["stone"]).is_err());
        let _ = fs::remove_file(&path);

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('format_version', '99')",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(
            sync(&path, &["stone"])
                .unwrap_err()
                .contains("不支持的 SQLite 材质库版本")
        );
        let _ = fs::remove_file(path);
    }
}
