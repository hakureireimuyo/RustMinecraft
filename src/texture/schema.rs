//! 制作资产库（`library.sqlite`）与游戏资源库（`materials.sqlite`）共用的底层 SQLite 表结构与二进制像素编解码。
//!
//! 两个库使用完全一致的表定义和 9 通道原始字节规格：
//! - 整图同值的通道做常数折叠（`state = 'default' | 'constant'`，`data_blob = NULL`）；
//! - 有逐像素变化的通道将顶行到底行、左列到右列的原始 `u8` 栅格经 `zlib` 无损压缩存入 `data_blob`，
//!   不经过任何 PNG 编码器、色彩空间转换或 Alpha 预乘。

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    io::{Read, Write},
    path::Path,
};

pub const FORMAT_VERSION: &str = "1";
pub const DEFAULT_GAME_DB: &str = "materials.sqlite";
pub const FACE_SLOTS: [&str; 6] = ["top", "bottom", "front", "back", "left", "right"];

pub const DDL: &str = "
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS materials (
    name            TEXT PRIMARY KEY,
    resolution      INTEGER NOT NULL CHECK (resolution IN (16, 32, 64, 128)),
    normal_mode     TEXT NOT NULL DEFAULT 'HEIGHT' CHECK (normal_mode IN ('HEIGHT', 'IMAGE')),
    normal_strength REAL NOT NULL DEFAULT 1.0,
    enabled_mask    INTEGER NOT NULL DEFAULT 3
);

CREATE TABLE IF NOT EXISTS material_channels (
    material    TEXT NOT NULL REFERENCES materials(name) ON DELETE CASCADE,
    channel     TEXT NOT NULL CHECK (channel IN (
        'color', 'opacity', 'normal_xy', 'ao', 'height',
        'roughness', 'metallic', 'f0', 'emissive'
    )),
    state       TEXT NOT NULL CHECK (state IN ('default', 'constant', 'texture')),
    const_value BLOB NOT NULL,
    data_blob   BLOB,
    PRIMARY KEY (material, channel)
);

CREATE TABLE IF NOT EXISTS block_roster (
    block_id     TEXT PRIMARY KEY,
    sort_order   INTEGER NOT NULL,
    mode         TEXT NOT NULL DEFAULT 'all' CHECK (mode IN ('all', 'faces')),
    all_material TEXT NOT NULL DEFAULT '',
    translucent  INTEGER NOT NULL DEFAULT 0 CHECK (translucent IN (0, 1))
);

CREATE TABLE IF NOT EXISTS block_faces (
    block_id TEXT NOT NULL REFERENCES block_roster(block_id) ON DELETE CASCADE,
    face     TEXT NOT NULL CHECK (face IN ('top', 'bottom', 'front', 'back', 'left', 'right')),
    material TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (block_id, face)
);
";

pub fn init_or_verify_writable(conn: &Connection, path: &Path, kind: &str) -> Result<(), String> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|err| format!("{}: 启用外键约束失败: {err}", path.display()))?;

    let has_meta: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("{}: 不是有效的 SQLite 数据库: {err}", path.display()))?;

    if has_meta {
        verify_version(conn, path)?;
    }

    conn.execute_batch(DDL)
        .map_err(|err| format!("{}: 初始化 SQLite 表结构失败: {err}", path.display()))?;
    ensure_roster_translucent_column(conn, path)?;

    if !has_meta {
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('format_version', ?1)",
            params![FORMAT_VERSION],
        )
        .map_err(|err| format!("{}: 写入 format_version 失败: {err}", path.display()))?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES ('kind', ?1)",
        params![kind],
    )
    .map_err(|err| format!("{}: 写入数据库角色元数据失败: {err}", path.display()))?;

    verify_version(conn, path)
}

fn ensure_roster_translucent_column(conn: &Connection, path: &Path) -> Result<(), String> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(block_roster)")
        .map_err(|err| format!("{}: 查询 block_roster 字段信息失败: {err}", path.display()))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| format!("{}: 读取 block_roster 字段列表失败: {err}", path.display()))?;
    for col in cols {
        if col.map_err(|err| format!("{}: 解析字段名失败: {err}", path.display()))? == "translucent"
        {
            return Ok(());
        }
    }
    conn.execute(
        "ALTER TABLE block_roster ADD COLUMN translucent INTEGER NOT NULL DEFAULT 0 CHECK (translucent IN (0, 1))",
        [],
    )
    .map_err(|err| format!("{}: 升级 block_roster.translucent 字段失败: {err}", path.display()))?;
    Ok(())
}

pub fn verify_version(conn: &Connection, path: &Path) -> Result<(), String> {
    let has_meta: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("{}: 读取 SQLite 元表失败: {err}", path.display()))?;
    if !has_meta {
        return Err(format!(
            "{}: 缺少 meta 表（需要 MC PBR SQLite v{FORMAT_VERSION} 资源库）",
            path.display()
        ));
    }
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'format_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("{}: 查询 format_version 失败: {err}", path.display()))?;

    match version.as_deref() {
        Some(FORMAT_VERSION) => Ok(()),
        Some(other) => Err(format!(
            "{}: 不支持的 SQLite 材质库版本 `{other}`（需要 format_version = {FORMAT_VERSION}）",
            path.display()
        )),
        None => Err(format!(
            "{}: meta 表缺少 format_version（需要 {FORMAT_VERSION}）",
            path.display()
        )),
    }
}

pub fn compress_grid(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(raw)
        .map_err(|err| format!("压缩材质通道字节失败: {err}"))?;
    encoder
        .finish()
        .map_err(|err| format!("完成材质通道压缩失败: {err}"))
}

pub fn decompress_grid(compressed: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    let decoder = ZlibDecoder::new(compressed);
    let mut out = Vec::with_capacity(expected_len);
    decoder
        .take(expected_len as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|err| format!("解压材质通道字节失败: {err}"))?;
    if out.len() != expected_len {
        return Err(format!(
            "材质通道字节长度不匹配: 期望 {expected_len} 字节，实际 {} 字节",
            out.len()
        ));
    }
    Ok(out)
}
