//! 资产公共协议阶段二（v2）：标准文件与 SQLite（SQLAR 未压缩子集）轻量资源包容器。
//!
//! - 文件原件保存在标准 `sqlar(name, mode, mtime, sz, data)` 表中，以规范相对路径为唯一键；
//! - 只接受未压缩的普通文件（`mode = 0o100644`，`sz == length(data) > 0`），不拆解像素或几何，不二次压缩；
//! - 枚举目录只查询路径与长度元数据，不把媒体 BLOB 常驻或整表读入宿主内存；
//! - 批量导入在同一事务中原子提交，任一文件非法或写入失败均完整回滚。

use crate::world::block;
use image::ImageDecoder;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, types::ValueRef};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
};

pub const FORMAT_VERSION: &str = "2";
pub const PACK_KIND: &str = "pack";
pub const REGULAR_FILE_MODE: i64 = 0o100644;
const FILE_TYPE_MASK: i64 = 0o170000;
const REGULAR_FILE_TYPE: i64 = 0o100000;
pub const MAX_PNG_BYTES: usize = 4 * 1024 * 1024;

const TEXTURE_SLOTS: [&str; 6] = [
    "basecolor.png",
    "normal.png",
    "orm.png",
    "emissive.png",
    "height.png",
    "f0.png",
];

const WINDOWS_RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// SQLAR 表保持与 SQLite CLI `.archive` 完全一致的列定义；另附 v2 最小元数据与绑定关系表。
pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sqlar (
    name  TEXT PRIMARY KEY,
    mode  INT,
    mtime INT,
    sz    INT,
    data  BLOB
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
    face     TEXT NOT NULL CHECK (face IN ('right', 'left', 'top', 'bottom', 'front', 'back')),
    material TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (block_id, face)
);

CREATE TABLE IF NOT EXISTS model_roster (
    state_key TEXT PRIMARY KEY,
    block_id  TEXT NOT NULL,
    mode      TEXT NOT NULL
);
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetKind {
    BlockModel { block: String },
    MaterialTexture { material: String, slot: String },
}

#[derive(Clone, Debug)]
pub struct StagedFile {
    pub logical_path: String,
    pub bytes: Vec<u8>,
}

/// 校验包内规范逻辑路径，解析其所属资产种类。
pub fn parse_logical_path(raw: &str) -> Result<(&str, AssetKind), String> {
    validate_clean_relative_key(raw)?;
    let segments: Vec<&str> = raw.split('/').collect();
    match segments.as_slice() {
        ["models", "blocks", file] => {
            let Some(stem) = file.strip_suffix(".glb") else {
                return Err(format!(
                    "模型路径 `{raw}` 必须使用 `.glb` 后缀，例如 models/blocks/door.glb"
                ));
            };
            validate_identifier(stem, "方块名")?;
            let Some(id) = block::id_named(stem) else {
                return Err(format!("模型路径 `{raw}` 指向未注册的方块 `{stem}`"));
            };
            let state = block::StateId::default_for(id).unwrap();
            if state.model_mode() == "procedural" {
                return Err(format!(
                    "方块 `{stem}` 采用专用程序渲染，不接受外部 GLB 模型"
                ));
            }
            Ok((
                raw,
                AssetKind::BlockModel {
                    block: stem.to_owned(),
                },
            ))
        }
        ["textures", material, file] => {
            validate_identifier(material, "材质名")?;
            if !TEXTURE_SLOTS.contains(file) {
                return Err(format!(
                    "贴图路径 `{raw}` 的用途 `{file}` 不受支持；允许: {}",
                    TEXTURE_SLOTS.join(", ")
                ));
            }
            Ok((
                raw,
                AssetKind::MaterialTexture {
                    material: (*material).to_owned(),
                    slot: (*file).to_owned(),
                },
            ))
        }
        _ => Err(format!(
            "逻辑路径 `{raw}` 不符合 v2 目录约定（允许 models/blocks/<方块>.glb 或 textures/<材质>/<用途>.png）"
        )),
    }
}

/// 解析并校验 GLB 中相对于模型所在目录的图片 URI，返回规范化后的包内逻辑路径。
pub fn resolve_relative_uri(model_logical_path: &str, uri: &str) -> Result<String, String> {
    validate_clean_relative_key(model_logical_path)?;
    if uri.is_empty() || uri.bytes().any(|b| b.is_ascii_control()) {
        return Err(format!("{model_logical_path}: 图片 URI 为空或含控制字符"));
    }
    if uri.contains('\\')
        || uri.starts_with('/')
        || uri.contains(':')
        || uri.contains('?')
        || uri.contains('#')
        || uri.contains('%')
    {
        return Err(format!(
            "{model_logical_path}: 图片 URI `{uri}` 必须是无转义、无协议头的包内相对路径"
        ));
    }
    let mut stack: Vec<&str> = model_logical_path.split('/').collect();
    stack.pop();
    for part in uri.split('/') {
        match part {
            "" | "." => {
                return Err(format!(
                    "{model_logical_path}: 图片 URI `{uri}` 含有空段或 `.`"
                ));
            }
            ".." => {
                if stack.pop().is_none() {
                    return Err(format!(
                        "{model_logical_path}: 图片 URI `{uri}` 越出了资源包根目录"
                    ));
                }
            }
            seg => {
                validate_path_segment(seg)?;
                stack.push(seg);
            }
        }
    }
    let resolved = stack.join("/");
    let (_, kind) = parse_logical_path(&resolved)
        .map_err(|e| format!("{model_logical_path}: 图片 URI `{uri}` 解析结果无效: {e}"))?;
    if !matches!(kind, AssetKind::MaterialTexture { .. }) {
        return Err(format!(
            "{model_logical_path}: 图片 URI `{uri}` 必须指向 textures/<材质>/<用途>.png"
        ));
    }
    Ok(resolved)
}

fn validate_clean_relative_key(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("逻辑路径不能为空".into());
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(format!("逻辑路径 `{path}` 不能以 `/` 开头或结尾"));
    }
    if path.contains('\\') || path.contains(':') {
        return Err(format!("逻辑路径 `{path}` 不能包含反斜杠或盘符冒号"));
    }
    if path.bytes().any(|b| b.is_ascii_control()) {
        return Err(format!("逻辑路径 `{path}` 不能包含控制字符"));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!("逻辑路径 `{path}` 不能包含空段、`.` 或 `..`"));
        }
        validate_path_segment(segment)?;
    }
    Ok(())
}

fn validate_path_segment(segment: &str) -> Result<(), String> {
    if segment.len() > 64
        || segment.starts_with('.')
        || segment.ends_with('.')
        || segment.starts_with(' ')
        || segment.ends_with(' ')
    {
        return Err(format!("路径段 `{segment}` 长度越界或首尾含有点/空格"));
    }
    if !segment
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(format!(
            "路径段 `{segment}` 只允许 ASCII 字母、数字、下划线、短横线和点"
        ));
    }
    let stem = segment.split('.').next().unwrap_or(segment);
    if WINDOWS_RESERVED
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return Err(format!("路径段 `{segment}` 与跨平台保留设备名冲突"));
    }
    Ok(())
}

fn validate_identifier(name: &str, label: &str) -> Result<(), String> {
    if !(1..=63).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(format!(
            "{label} `{name}` 只允许 1–63 个小写 ASCII 字母、数字、下划线或短横线"
        ));
    }
    if WINDOWS_RESERVED
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        return Err(format!("{label} `{name}` 与保留设备名冲突"));
    }
    Ok(())
}

/// 校验单个原件字节的媒体格式与项目边界，返回贴图分辨率（若是 PNG）。
fn validate_asset_bytes(
    logical_path: &str,
    kind: &AssetKind,
    bytes: &[u8],
) -> Result<Option<u32>, String> {
    if bytes.is_empty() {
        return Err(format!("{logical_path}: 原件不能为空文件"));
    }
    match kind {
        AssetKind::BlockModel { block } => {
            if bytes.len() > block::MAX_MODEL_BYTES {
                return Err(format!(
                    "{logical_path}: GLB 大小 {} 字节超过上限 {} 字节",
                    bytes.len(),
                    block::MAX_MODEL_BYTES
                ));
            }
            block::validate_glb_for_block(block, bytes)
                .map_err(|e| format!("{logical_path}: {e}"))?;
            validate_glb_images(logical_path, bytes)?;
            Ok(None)
        }
        AssetKind::MaterialTexture { .. } => {
            let resolution = validate_png_bytes(logical_path, bytes)?;
            Ok(Some(resolution))
        }
    }
}

fn validate_glb_images(logical_path: &str, bytes: &[u8]) -> Result<(), String> {
    let images = block::inspect_glb_images(bytes).map_err(|e| format!("{logical_path}: {e}"))?;
    for (idx, image) in images.into_iter().enumerate() {
        match image {
            block::GlbImage::Uri(uri) => {
                resolve_relative_uri(logical_path, &uri)?;
            }
            block::GlbImage::EmbeddedPng(png_bytes) => {
                validate_png_bytes(&format!("{logical_path}#image{idx}"), &png_bytes)?;
            }
        }
    }
    Ok(())
}

/// 严格校验标准静态 8 位正方形 PNG（16/32/64/128），拒绝伪后缀、APNG 动画、截断和损坏数据。
pub fn validate_png_bytes(label: &str, bytes: &[u8]) -> Result<u32, String> {
    decode_png_bytes(label, bytes).map(|(width, _, _)| width)
}

pub(crate) fn decode_png_bytes(
    label: &str,
    bytes: &[u8],
) -> Result<(u32, image::ColorType, Vec<u8>), String> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() > MAX_PNG_BYTES {
        return Err(format!(
            "{label}: PNG 大小 {} 字节超过上限 {} 字节",
            bytes.len(),
            MAX_PNG_BYTES
        ));
    }
    if !bytes.starts_with(PNG_SIG) {
        return Err(format!("{label}: 不是有效的 PNG 文件头"));
    }
    validate_png_chunks(label, bytes)?;

    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
        .map_err(|e| format!("{label}: PNG 头解析失败: {e}"))?;
    let (w, h) = decoder.dimensions();
    if w != h || !matches!(w, 16 | 32 | 64 | 128) {
        return Err(format!(
            "{label}: 贴图尺寸 {w}x{h} 不受支持，需要 16、32、64 或 128 的正方形"
        ));
    }
    let color = decoder.color_type();
    if color.bytes_per_pixel() > 4
        || !matches!(
            color,
            image::ColorType::L8
                | image::ColorType::La8
                | image::ColorType::Rgb8
                | image::ColorType::Rgba8
        )
    {
        return Err(format!(
            "{label}: 不支持的 PNG 色彩位深 {color:?}，首批只接受 8 位 PNG"
        ));
    }
    let mut decoded = vec![
        0u8;
        usize::try_from(decoder.total_bytes())
            .map_err(|_| format!("{label}: 像素缓冲溢出"))?
    ];
    decoder
        .read_image(&mut decoded)
        .map_err(|e| format!("{label}: PNG 图像数据损坏或被截断: {e}"))?;
    Ok((w, color, decoded))
}

fn validate_png_chunks(label: &str, bytes: &[u8]) -> Result<(), String> {
    let mut pos = 8usize;
    let mut first = true;
    let mut saw_idat = false;
    loop {
        if pos + 12 > bytes.len() {
            return Err(format!("{label}: PNG 块结构被截断，缺少完整的 IEND"));
        }
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        if !kind.iter().all(u8::is_ascii_alphabetic) {
            return Err(format!("{label}: PNG 含有非法块类型标识"));
        }
        if first && (kind != b"IHDR" || len != 13) {
            return Err(format!("{label}: PNG 首块必须是 13 字节的 IHDR"));
        }
        first = false;
        if kind == b"acTL" || kind == b"fcTL" || kind == b"fdAT" {
            return Err(format!("{label}: 不支持 APNG 动画贴图，请导出静态 PNG"));
        }
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .filter(|&end| end + 4 <= bytes.len())
            .ok_or_else(|| format!("{label}: PNG 块数据被截断"))?;
        let expected_crc = u32::from_be_bytes(bytes[data_end..data_end + 4].try_into().unwrap());
        let mut crc = flate2::Crc::new();
        crc.update(&bytes[pos + 4..data_end]);
        if crc.sum() != expected_crc {
            return Err(format!("{label}: PNG 块校验和（CRC32）不匹配，文件已损坏"));
        }
        if kind == b"IDAT" {
            saw_idat = true;
        }
        pos = data_end + 4;
        if kind == b"IEND" {
            if len != 0 {
                return Err(format!("{label}: PNG IEND 块长度必须为 0"));
            }
            if !saw_idat {
                return Err(format!("{label}: PNG 缺少 IDAT 像素块"));
            }
            if pos != bytes.len() {
                return Err(format!(
                    "{label}: PNG IEND 之后存在 {} 个多余尾随字节",
                    bytes.len() - pos
                ));
            }
            return Ok(());
        }
    }
}

/// 版本检查、补建可选名单表和调用方的修改共用事务；失败只清理本次新建的文件。
pub(crate) fn write_pack<T>(
    path: &Path,
    edit: impl FnOnce(&Transaction<'_>, bool) -> Result<T, String>,
) -> Result<T, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_dir_no_symlink_escape(parent)?;
    }
    reject_symlink(path)?;
    let created = match fs::File::create_new(path) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(format!("{}: 创建资源包失败: {e}", path.display())),
    };
    let result = (|| {
        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| format!("{}: 打开资源包失败: {e}", path.display()))?;
        conn.execute_batch("PRAGMA foreign_keys = ON")
            .map_err(|e| format!("{}: 启用外键失败: {e}", path.display()))?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| format!("{}: 开启资源包事务失败: {e}", path.display()))?;
        if !created {
            verify_pack_header(&tx, path)?;
        }
        tx.execute_batch(DDL)
            .map_err(|e| format!("{}: 初始化 v2 表结构失败: {e}", path.display()))?;
        if created {
            tx.execute(
                "INSERT INTO meta (key, value) VALUES ('format_version', ?1), ('kind', ?2)",
                [FORMAT_VERSION, PACK_KIND],
            )
            .map_err(|e| format!("{}: 写入资源包版本元数据失败: {e}", path.display()))?;
        }
        let value = edit(&tx, created)?;
        tx.commit()
            .map_err(|e| format!("{}: 提交资源包事务失败: {e}", path.display()))?;
        Ok(value)
    })();
    if created && result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

pub fn open_readonly(path: &Path) -> Result<Connection, String> {
    if !path.is_file() {
        return Err(format!("{}: 找不到 SQLite 资源包文件", path.display()));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{}: 只读打开资源包失败: {e}", path.display()))?;
    // The header, directory and BLOBs must all describe the same revision, including in WAL mode.
    conn.execute_batch("BEGIN DEFERRED")
        .map_err(|e| format!("{}: 开启只读快照失败: {e}", path.display()))?;
    verify_pack_header(&conn, path)?;
    Ok(conn)
}

/// 零拷贝只读挂载编译期内嵌的 v2 资源包字节（不落盘、不解压临时文件）。
pub fn open_embedded_readonly(label: &Path, bytes: &'static [u8]) -> Result<Connection, String> {
    if bytes.len() < 100 || !bytes.starts_with(b"SQLite format 3\0") {
        return Err(format!(
            "{}: 内嵌数据不是有效的 SQLite 数据库",
            label.display()
        ));
    }
    let mut conn = Connection::open_in_memory()
        .map_err(|e| format!("{}: 初始化内嵌资源包连接失败: {e}", label.display()))?;
    conn.deserialize_bytes(rusqlite::DatabaseName::Main, bytes)
        .map_err(|e| format!("{}: 挂载内嵌资源包失败: {e}", label.display()))?;
    conn.execute_batch("BEGIN DEFERRED")
        .map_err(|e| format!("{}: 开启只读快照失败: {e}", label.display()))?;
    verify_pack_header(&conn, label)?;
    Ok(conn)
}

pub fn verify_pack_header(conn: &Connection, path: &Path) -> Result<(), String> {
    let has_table = |table: &str| -> Result<bool, String> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )
        .map_err(|e| format!("{}: 不是有效的 SQLite 数据库: {e}", path.display()))
    };
    if !has_table("meta")? {
        return Err(format!(
            "{}: 缺少 v2 资源包必需的 meta 表（不能将任意 SQLite 或归档库直接当作游戏资源包）",
            path.display()
        ));
    }
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'format_version' GROUP BY key HAVING count(*) = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("{}: 读取 format_version 失败: {e}", path.display()))?;
    match version.as_deref() {
        Some(FORMAT_VERSION) => {}
        Some("1") => {
            return Err(format!(
                "{}: 检测到旧版 v1 材质库（format_version = 1）；请备份原库和制作工程，用 roster --output 新包.sqlite 创建 v2 包，再用 pack import 重新发布标准 GLB/PNG",
                path.display()
            ));
        }
        Some(other) => {
            return Err(format!(
                "{}: 不支持的资源包 format_version = {other}（期望 {FORMAT_VERSION}）",
                path.display()
            ));
        }
        None => {
            return Err(format!(
                "{}: meta 中的 format_version 缺失或重复",
                path.display()
            ));
        }
    }
    let kind: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'kind' GROUP BY key HAVING count(*) = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("{}: 读取 kind 失败: {e}", path.display()))?;
    if kind.as_deref() != Some(PACK_KIND) {
        return Err(format!(
            "{}: 资源包角色 kind = {:?} 无效（期望 `{PACK_KIND}`），请从制作库另行发布游戏包",
            path.display(),
            kind
        ));
    }
    if !has_table("sqlar")? {
        return Err(format!("{}: v2 资源包缺少 sqlar 表", path.display()));
    }
    // A SQLite backup copies every table, including drafts accidentally left in a game pack.
    let extra: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*'
             AND name NOT IN ('meta', 'sqlar', 'block_roster', 'block_faces', 'model_roster') LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("{}: 无法检查资源包表: {e}", path.display()))?;
    if let Some(table) = extra {
        return Err(format!(
            "{}: v2 游戏包包含额外表 `{table}`，请将制作数据与草稿留在母库，另行发布纯游戏包",
            path.display()
        ));
    }
    Ok(())
}

/// 枚举资源包目录索引并校验 SQLAR 行元数据（不把 `data` BLOB 读入宿主内存）。
pub fn list_entries(path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let conn = open_readonly(path)?;
    list_entries_on(&conn, path)
}

pub(crate) fn list_entries_on(conn: &Connection, path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT name, mode, mtime, sz, typeof(data), length(data) FROM sqlar ORDER BY name",
        )
        .map_err(|e| format!("{}: 查询 sqlar 目录失败: {e}", path.display()))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("{}: 遍历 sqlar 目录失败: {e}", path.display()))?;
    let mut entries = Vec::new();
    let mut lower_seen: HashMap<String, String> = HashMap::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("{}: 读取 sqlar 行失败: {e}", path.display()))?
    {
        let name = match row.get_ref(0).map_err(|e| e.to_string())? {
            ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                .map_err(|e| format!("{}: sqlar.name 非 UTF-8: {e}", path.display()))?
                .to_owned(),
            _ => return Err(format!("{}: sqlar.name 必须是 TEXT", path.display())),
        };
        parse_logical_path(&name).map_err(|e| format!("{}: {e}", path.display()))?;
        let folded = name.to_ascii_lowercase();
        if let Some(prev) = lower_seen.insert(folded, name.clone()) {
            return Err(format!(
                "{}: 逻辑路径 `{prev}` 与 `{name}` 在大小写折叠后冲突",
                path.display()
            ));
        }

        let mode = match row.get_ref(1).map_err(|e| e.to_string())? {
            ValueRef::Integer(v) => v,
            _ => return Err(format!("{}: `{name}` 的 mode 必须是整数", path.display())),
        };
        if mode <= 0 || (mode & FILE_TYPE_MASK) != REGULAR_FILE_TYPE {
            return Err(format!(
                "{}: `{name}` 的 mode = {mode:#o} 不是普通文件（拒绝目录、符号链接或特殊记录）",
                path.display()
            ));
        }
        let mtime = match row.get_ref(2).map_err(|e| e.to_string())? {
            ValueRef::Integer(v) => v,
            _ => return Err(format!("{}: `{name}` 的 mtime 必须是整数", path.display())),
        };
        if mtime < 0 {
            return Err(format!("{}: `{name}` 的 mtime 不能为负数", path.display()));
        }
        let sz = match row.get_ref(3).map_err(|e| e.to_string())? {
            ValueRef::Integer(v) => v,
            _ => return Err(format!("{}: `{name}` 的 sz 必须是整数", path.display())),
        };
        let data_type: String = row
            .get(4)
            .map_err(|e| format!("{}: `{name}` 读取 typeof(data) 失败: {e}", path.display()))?;
        if data_type != "blob" {
            return Err(format!(
                "{}: `{name}` 的 data 类型为 `{data_type}`，必须是原始 BLOB",
                path.display()
            ));
        }
        let actual_len: i64 = row
            .get(5)
            .map_err(|e| format!("{}: `{name}` 读取 length(data) 失败: {e}", path.display()))?;
        if sz <= 0 || actual_len <= 0 {
            return Err(format!(
                "{}: `{name}` 不能为空文件或目录记录",
                path.display()
            ));
        }
        if sz != actual_len {
            return Err(format!(
                "{}: `{name}` 的 sz ({sz}) 与 data 字节长度 ({actual_len}) 不一致（拒绝 SQLAR 压缩行或截断数据）",
                path.display()
            ));
        }
        let size = usize::try_from(actual_len)
            .map_err(|_| format!("{}: `{name}` 文件大小溢出", path.display()))?;
        let (_, kind) = parse_logical_path(&name).unwrap();
        let max_allowed = match kind {
            AssetKind::BlockModel { .. } => block::MAX_MODEL_BYTES,
            AssetKind::MaterialTexture { .. } => MAX_PNG_BYTES,
        };
        if size > max_allowed {
            return Err(format!(
                "{}: `{name}` 大小 {size} 字节超过类型上限 {max_allowed} 字节",
                path.display()
            ));
        }
        entries.push(ArchiveEntry { name, size });
    }
    Ok(entries)
}

/// 按规范逻辑路径读取单份原件的原始字节（逐字节原样返回，不做任何解码重编码）。
pub fn read_original(path: &Path, logical_path: &str) -> Result<Vec<u8>, String> {
    let conn = open_readonly(path)?;
    read_original_on(&conn, path, logical_path)
}

pub(crate) fn read_original_on(
    conn: &Connection,
    path: &Path,
    logical_path: &str,
) -> Result<Vec<u8>, String> {
    let (_, kind) =
        parse_logical_path(logical_path).map_err(|e| format!("{}: {e}", path.display()))?;
    let max_allowed = match kind {
        AssetKind::BlockModel { .. } => block::MAX_MODEL_BYTES,
        AssetKind::MaterialTexture { .. } => MAX_PNG_BYTES,
    };
    let meta: Option<(i64, i64, String, i64)> = conn
        .query_row(
            "SELECT mode, sz, typeof(data), length(data) FROM sqlar WHERE name = ?1",
            [logical_path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|e| format!("{}: 查询 `{logical_path}` 失败: {e}", path.display()))?;
    let Some((mode, sz, data_type, len)) = meta else {
        return Err(format!(
            "{}: 资源包中不存在逻辑路径 `{logical_path}`",
            path.display()
        ));
    };
    if mode <= 0 || (mode & FILE_TYPE_MASK) != REGULAR_FILE_TYPE {
        return Err(format!(
            "{}: `{logical_path}` 的 mode = {mode:#o} 不是普通文件",
            path.display()
        ));
    }
    if data_type != "blob" || sz <= 0 || sz != len {
        return Err(format!(
            "{}: `{logical_path}` 的 SQLAR 记录非法（type={data_type}, sz={sz}, len={len}）",
            path.display()
        ));
    }
    let size = usize::try_from(len)
        .ok()
        .filter(|&n| n <= max_allowed)
        .ok_or_else(|| {
            format!(
                "{}: `{logical_path}` 大小 {len} 字节超过上限 {max_allowed} 字节",
                path.display()
            )
        })?;
    let bytes: Vec<u8> = conn
        .query_row(
            "SELECT data FROM sqlar WHERE name = ?1",
            [logical_path],
            |row| row.get(0),
        )
        .map_err(|e| format!("{}: 读取 `{logical_path}` BLOB 失败: {e}", path.display()))?;
    if bytes.len() != size {
        return Err(format!(
            "{}: `{logical_path}` 读取长度与索引不一致",
            path.display()
        ));
    }
    Ok(bytes)
}

/// 完整校验单个 v2 资源包的所有文件原件、媒体格式及同包材质尺寸一致性。
pub fn check_pack(path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let member = open_member(path)?;
    check_member(&member)?;
    Ok(member.entries)
}

fn check_member(member: &PackMember) -> Result<Vec<(&str, u32)>, String> {
    let path = &member.root;
    let mut material_sizes: HashMap<String, (String, u32)> = HashMap::new();
    let mut textures = Vec::new();
    for entry in &member.entries {
        let (_, kind) = parse_logical_path(&entry.name).unwrap();
        let bytes = read_original_on(&member.conn, path, &entry.name)?;
        let res = validate_asset_bytes(&entry.name, &kind, &bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let (AssetKind::MaterialTexture { material, .. }, Some(w)) = (kind, res) {
            textures.push((entry.name.as_str(), w));
            if let Some((first_path, first_w)) = material_sizes.get(&material) {
                if *first_w != w {
                    return Err(format!(
                        "{}: 材质 `{material}` 的贴图尺寸不一致：`{first_path}` 为 {first_w}x{first_w}，`{}` 为 {w}x{w}",
                        path.display(),
                        entry.name
                    ));
                }
            } else {
                material_sizes.insert(material, (entry.name.clone(), w));
            }
        }
    }
    Ok(textures)
}

/// 从磁盘目录（或单个文件 + 显式 `--as` 逻辑路径）导入原件到 v2 资源包。
/// 任一输入文件非法、符号链接越界或数据库提交失败时保留旧包不变。
pub fn import_from_disk(
    pack_path: &Path,
    source: &Path,
    explicit_logical_path: Option<&str>,
) -> Result<Vec<ArchiveEntry>, String> {
    reject_symlink(source)?;
    let meta = fs::symlink_metadata(source)
        .map_err(|e| format!("无法访问导入源 {}: {e}", source.display()))?;
    let mut staged = Vec::new();
    if meta.is_file() {
        let Some(logical) = explicit_logical_path else {
            return Err(format!(
                "导入单个文件 {} 时必须用 --as <逻辑路径> 指定包内路径，例如 --as models/blocks/door.glb",
                source.display()
            ));
        };
        let (_, kind) = parse_logical_path(logical)?;
        let max_bytes = match kind {
            AssetKind::BlockModel { .. } => block::MAX_MODEL_BYTES,
            AssetKind::MaterialTexture { .. } => MAX_PNG_BYTES,
        };
        let bytes = read_bounded_file(source, max_bytes)?;
        staged.push(StagedFile {
            logical_path: logical.to_owned(),
            bytes,
        });
    } else if meta.is_dir() {
        if explicit_logical_path.is_some() {
            return Err("导入整个目录时不能同时指定 --as <逻辑路径>".into());
        }
        collect_directory_files(source, source, &mut staged)?;
        if staged.is_empty() {
            return Err(format!("目录 {} 中没有可导入的原件", source.display()));
        }
    } else {
        return Err(format!("{}: 只接受普通文件或目录", source.display()));
    }
    staged.sort_by(|a, b| a.logical_path.cmp(&b.logical_path));
    import_staged(pack_path, &staged)
}

fn collect_directory_files(
    root: &Path,
    current: &Path,
    out: &mut Vec<StagedFile>,
) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(current)
        .map_err(|e| format!("读取目录 {} 失败: {e}", current.display()))?
        .collect::<Result<_, _>>()
        .map_err(|e| format!("遍历目录 {} 失败: {e}", current.display()))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("读取 {} 元数据失败: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{}: 拒绝沿符号链接导入，请使用目录内的真实文件",
                path.display()
            ));
        }
        if meta.is_dir() {
            collect_directory_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| format!("{}: 越出导入根目录", path.display()))?;
            let logical = relative_path_to_logical(rel)?;
            let (_, kind) = parse_logical_path(&logical)?;
            let max_bytes = match kind {
                AssetKind::BlockModel { .. } => block::MAX_MODEL_BYTES,
                AssetKind::MaterialTexture { .. } => MAX_PNG_BYTES,
            };
            let bytes = read_bounded_file(&path, max_bytes)?;
            out.push(StagedFile {
                logical_path: logical,
                bytes,
            });
        } else {
            return Err(format!("{}: 不支持的特殊文件类型", path.display()));
        }
    }
    Ok(())
}

fn relative_path_to_logical(rel: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(os) => {
                let s = os
                    .to_str()
                    .ok_or_else(|| format!("{}: 文件名不是有效 UTF-8", rel.display()))?;
                parts.push(s);
            }
            _ => {
                return Err(format!("{}: 相对路径包含非法组件", rel.display()));
            }
        }
    }
    Ok(parts.join("/"))
}

fn read_bounded_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take((max_bytes + 1) as u64).read_to_end(&mut bytes))
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "{}: 文件超过允许上限 {} 字节",
            path.display(),
            max_bytes
        ));
    }
    Ok(bytes)
}

/// 在单个 SQLite 事务中原子验证并写入一批内存原件；测试可注入钩子验证中途失败回滚。
pub fn import_staged(pack_path: &Path, files: &[StagedFile]) -> Result<Vec<ArchiveEntry>, String> {
    import_staged_with_hook(pack_path, files, |_| Ok(()))
}

pub(crate) fn import_staged_with_hook(
    pack_path: &Path,
    files: &[StagedFile],
    after_writes: impl FnOnce(&Transaction<'_>) -> Result<(), String>,
) -> Result<Vec<ArchiveEntry>, String> {
    if files.is_empty() {
        return Err("导入列表不能为空".into());
    }
    // 1. 打开数据库或开启写事务前，先在内存中完整校验整批输入，避免坏输入触碰或创建目标库文件。
    let mut batch_exact = HashSet::new();
    let mut batch_folded: HashMap<String, &str> = HashMap::new();
    let mut batch_mat_sizes: HashMap<String, (&str, u32)> = HashMap::new();
    for item in files {
        let (_, kind) = parse_logical_path(&item.logical_path)?;
        if !batch_exact.insert(item.logical_path.as_str()) {
            return Err(format!("同一批次包含重复逻辑路径 `{}`", item.logical_path));
        }
        let folded = item.logical_path.to_ascii_lowercase();
        if let Some(prev) = batch_folded.insert(folded, item.logical_path.as_str()) {
            return Err(format!(
                "逻辑路径 `{prev}` 与 `{}` 在大小写折叠后冲突",
                item.logical_path
            ));
        }
        let res = validate_asset_bytes(&item.logical_path, &kind, &item.bytes)?;
        if let (AssetKind::MaterialTexture { material, .. }, Some(w)) = (kind, res) {
            if let Some((first_path, first_w)) = batch_mat_sizes.get(&material) {
                if *first_w != w {
                    return Err(format!(
                        "材质 `{material}` 贴图尺寸不一致：`{first_path}` 为 {first_w}x{first_w}，`{}` 为 {w}x{w}",
                        item.logical_path
                    ));
                }
            } else {
                batch_mat_sizes.insert(material, (item.logical_path.as_str(), w));
            }
        }
    }

    // 2. 在单个 SQLite 事务内校验与包内既有条目的冲突并整批写入。
    write_pack(pack_path, |tx, _| {
        let existing = list_entries_on(tx, pack_path)?;
        let mut existing_folded: HashMap<String, String> = existing
            .iter()
            .map(|e| (e.name.to_ascii_lowercase(), e.name.clone()))
            .collect();

        for item in files {
            let folded = item.logical_path.to_ascii_lowercase();
            if let Some(prev) = existing_folded.get(&folded)
                && prev != &item.logical_path
            {
                return Err(format!(
                    "{}: 导入 `{}` 与包内已有路径 `{prev}` 大小写冲突",
                    pack_path.display(),
                    item.logical_path
                ));
            }
            existing_folded.insert(folded, item.logical_path.clone());

            let sz = i64::try_from(item.bytes.len()).unwrap();
            tx.execute(
                "INSERT INTO sqlar (name, mode, mtime, sz, data) VALUES (?1, ?2, 0, ?3, ?4)
                 ON CONFLICT(name) DO UPDATE SET mode = excluded.mode, mtime = 0, sz = excluded.sz, data = excluded.data",
                rusqlite::params![item.logical_path, REGULAR_FILE_MODE, sz, item.bytes],
            )
            .map_err(|e| {
                format!(
                    "{}: 写入 `{}` 失败: {e}",
                    pack_path.display(),
                    item.logical_path
                )
            })?;
        }

        // 核对写入后包内每个被触及材质的所有贴图分辨率仍保持一致。
        for (material, (new_path, new_w)) in &batch_mat_sizes {
            let prefix = format!("textures/{material}/%");
            let mut stmt = tx
                .prepare("SELECT name, data FROM sqlar WHERE name LIKE ?1")
                .map_err(|e| format!("{}: 核对材质 `{material}` 失败: {e}", pack_path.display()))?;
            let rows = stmt
                .query_map([prefix], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
                })
                .map_err(|e| format!("{}: 遍历材质 `{material}` 失败: {e}", pack_path.display()))?;
            for row in rows {
                let (other_name, other_bytes) =
                    row.map_err(|e| format!("{}: {e}", pack_path.display()))?;
                if let Ok((_, AssetKind::MaterialTexture { material: m, .. })) =
                    parse_logical_path(&other_name)
                    && &m == material
                {
                    let other_w = validate_png_bytes(&other_name, &other_bytes)
                        .map_err(|e| format!("{}: {e}", pack_path.display()))?;
                    if other_w != *new_w {
                        return Err(format!(
                            "{}: 材质 `{material}` 贴图尺寸冲突：`{new_path}` 为 {new_w}x{new_w}，包内 `{other_name}` 为 {other_w}x{other_w}",
                            pack_path.display()
                        ));
                    }
                }
            }
        }

        after_writes(tx)?;

        Ok(files
            .iter()
            .map(|f| ArchiveEntry {
                name: f.logical_path.clone(),
                size: f.bytes.len(),
            })
            .collect())
    })
}

/// 从 v2 资源包按逻辑路径导出原始字节到指定目录（保持包内相对目录结构，拒绝符号链接越界与目标冲突）。
pub fn export_originals(
    pack_path: &Path,
    output_dir: &Path,
    filter_path: Option<&str>,
) -> Result<Vec<ArchiveEntry>, String> {
    let conn = open_readonly(pack_path)?;
    let selected: Vec<ArchiveEntry> = match filter_path {
        Some(key) => {
            parse_logical_path(key).map_err(|e| format!("{}: {e}", pack_path.display()))?;
            // 同时检查包目录索引无全局结构错误，并定位目标项。
            let all = list_entries_on(&conn, pack_path)?;
            let entry = all.into_iter().find(|e| e.name == key).ok_or_else(|| {
                format!("{}: 资源包中不存在逻辑路径 `{key}`", pack_path.display())
            })?;
            vec![entry]
        }
        None => {
            let all = list_entries_on(&conn, pack_path)?;
            if all.is_empty() {
                return Err(format!(
                    "{}: 资源包没有任何可导出的文件",
                    pack_path.display()
                ));
            }
            all
        }
    };
    let mut payload = Vec::with_capacity(selected.len());
    for entry in selected {
        let bytes = read_original_on(&conn, pack_path, &entry.name)?;
        payload.push((entry.name, bytes));
    }
    write_payload(output_dir, payload)
}

/// 按相对目录写出一批原件：先预检全部目标，再逐个原子写入；任一失败则删除本批已写文件与新建目录。
fn write_payload(
    output_dir: &Path,
    payload: Vec<(String, Vec<u8>)>,
) -> Result<Vec<ArchiveEntry>, String> {
    ensure_dir_no_symlink_escape(output_dir)?;
    let mut payloads: BTreeMap<PathBuf, (ArchiveEntry, Vec<u8>)> = BTreeMap::new();
    for (name, bytes) in payload {
        let dest = join_logical_under(output_dir, &name)?;
        if fs::symlink_metadata(&dest).is_ok() {
            return Err(format!(
                "{}: 导出目标已存在，拒绝覆盖已有文件或链接",
                dest.display()
            ));
        }
        let entry = ArchiveEntry {
            name,
            size: bytes.len(),
        };
        payloads.insert(dest, (entry, bytes));
    }

    let mut written_files: Vec<PathBuf> = Vec::new();
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    let write_result = (|| -> Result<Vec<ArchiveEntry>, String> {
        let mut report = Vec::new();
        for (dest, (entry, bytes)) in payloads {
            if let Some(parent) = dest.parent() {
                create_subdirs_tracked(output_dir, parent, &mut created_dirs)?;
            }
            write_atomic_new(&dest, &bytes)?;
            written_files.push(dest);
            report.push(entry);
        }
        Ok(report)
    })();

    if let Err(err) = write_result {
        for file in written_files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in created_dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        return Err(err);
    }
    write_result
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(format!("{}: 拒绝操作符号链接", path.display()));
    }
    Ok(())
}

/// 逐级检查并创建目标目录，拒绝经过任何已存在的符号链接组件。
fn ensure_dir_no_symlink_escape(dir: &Path) -> Result<(), String> {
    let mut cur = PathBuf::new();
    for comp in dir.components() {
        cur.push(comp);
        if matches!(comp, Component::RootDir | Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("{}: 路径包含符号链接，拒绝越界写入", cur.display()));
                }
                if !meta.is_dir() {
                    return Err(format!("{}: 目标路径已存在且不是目录", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur)
                    .map_err(|err| format!("创建目录 {} 失败: {err}", cur.display()))?;
            }
            Err(e) => {
                return Err(format!("检查目录 {} 失败: {e}", cur.display()));
            }
        }
    }
    Ok(())
}

fn join_logical_under(base: &Path, logical: &str) -> Result<PathBuf, String> {
    validate_clean_relative_key(logical)?;
    let mut cur = base.to_path_buf();
    for seg in logical.split('/') {
        cur.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(format!("{}: 导出路径命中符号链接，拒绝越界", cur.display()));
        }
    }
    Ok(cur)
}

fn create_subdirs_tracked(
    root: &Path,
    target_parent: &Path,
    created: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let rel = target_parent
        .strip_prefix(root)
        .map_err(|_| format!("{}: 越出导出根目录", target_parent.display()))?;
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("{}: 导出子目录为符号链接，拒绝写入", cur.display()));
                }
                if !meta.is_dir() {
                    return Err(format!("{}: 路径已被非目录文件占用", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur)
                    .map_err(|err| format!("创建导出子目录 {} 失败: {err}", cur.display()))?;
                created.push(cur.clone());
            }
            Err(e) => {
                return Err(format!("检查导出子目录 {} 失败: {e}", cur.display()));
            }
        }
    }
    Ok(())
}

fn write_atomic_new(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = dest.parent().ok_or("缺少父目录")?;
    let name = dest.file_name().and_then(|s| s.to_str()).unwrap_or("asset");
    let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dest)
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写出原件 {} 失败: {err}", dest.display()));
    }
    Ok(())
}

/// 在 v2 资源包中设置整块材质绑定（`material` 为空表示本包不声明覆盖）。
pub fn set_block_all(pack_path: &Path, block_id: &str, material: &str) -> Result<(), String> {
    validate_identifier(block_id, "方块名")?;
    let mat = material.trim();
    if !mat.is_empty() {
        validate_identifier(mat, "材质名")?;
    }
    write_pack(pack_path, |tx, _| {
        let is_trans = i64::from(block::id_named(block_id).is_some_and(block::accepts_opacity));
        let next_order: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM block_roster",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("{}: 查询排序号失败: {e}", pack_path.display()))?;
        tx.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material, translucent)
             VALUES (?1, ?2, 'all', ?3, ?4)
             ON CONFLICT(block_id) DO UPDATE SET mode = 'all', all_material = excluded.all_material, translucent = excluded.translucent",
            rusqlite::params![block_id, next_order, mat, is_trans],
        )
        .map_err(|e| format!("{}: 更新 `{block_id}` 整块绑定失败: {e}", pack_path.display()))?;
        tx.execute("DELETE FROM block_faces WHERE block_id = ?1", [block_id])
            .map_err(|e| {
                format!(
                    "{}: 清理 `{block_id}` 旧逐面绑定失败: {e}",
                    pack_path.display()
                )
            })?;
        Ok(())
    })
}

/// 在 v2 资源包中以 `faces` 模式设置指定面的材质选择（`material == ""` 表示显式清空下层绑定）。
pub fn set_block_faces(
    pack_path: &Path,
    block_id: &str,
    faces: &[(&str, &str)],
) -> Result<(), String> {
    const ALLOWED_FACES: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];
    validate_identifier(block_id, "方块名")?;
    for &(face, mat) in faces {
        if !ALLOWED_FACES.contains(&face) {
            return Err(format!(
                "未知方块面 `{face}`（允许 right/left/top/bottom/front/back）"
            ));
        }
        let m = mat.trim();
        if !m.is_empty() {
            validate_identifier(m, "材质名")?;
        }
    }
    write_pack(pack_path, |tx, _| {
        let is_trans = i64::from(block::id_named(block_id).is_some_and(block::accepts_opacity));
        let next_order: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM block_roster",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("{}: 查询排序号失败: {e}", pack_path.display()))?;
        tx.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material, translucent)
             VALUES (?1, ?2, 'faces', '', ?3)
             ON CONFLICT(block_id) DO UPDATE SET mode = 'faces', all_material = '', translucent = excluded.translucent",
            rusqlite::params![block_id, next_order, is_trans],
        )
        .map_err(|e| format!("{}: 切换 `{block_id}` 为 faces 模式失败: {e}", pack_path.display()))?;
        for &(face, mat) in faces {
            tx.execute(
                "INSERT INTO block_faces (block_id, face, material) VALUES (?1, ?2, ?3)
                 ON CONFLICT(block_id, face) DO UPDATE SET material = excluded.material",
                rusqlite::params![block_id, face, mat.trim()],
            )
            .map_err(|e| {
                format!(
                    "{}: 设置 `{block_id}.{face}` 绑定失败: {e}",
                    pack_path.display()
                )
            })?;
        }
        Ok(())
    })
}

#[derive(Clone, Copy, Debug)]
pub enum PackInput<'a> {
    Disk(&'a Path),
    Embedded {
        label: &'a Path,
        bytes: &'static [u8],
    },
}

impl<'a> PackInput<'a> {
    pub fn path(self) -> &'a Path {
        match self {
            Self::Disk(path) | Self::Embedded { label: path, .. } => path,
        }
    }
}

/// 一个已打开并固定读取快照的 v2 资源包。
pub struct PackMember {
    pub root: PathBuf,
    pub conn: Connection,
    pub entries: Vec<ArchiveEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedPack {
    pub root: PathBuf,
    pub reason: String,
}

/// Only a failure attributable to one source can be recovered by removing a pack.
#[derive(Debug)]
pub(crate) struct PackError {
    pub member: Option<usize>,
    pub reason: String,
}

impl PackError {
    pub fn at(member: usize, reason: String) -> Self {
        Self {
            member: Some(member),
            reason,
        }
    }

    pub fn context(mut self, label: &str) -> Self {
        self.reason = format!("{label}: {}", self.reason);
        self
    }
}

impl From<String> for PackError {
    fn from(reason: String) -> Self {
        Self {
            member: None,
            reason,
        }
    }
}

/// 按叠加顺序（后者优先）合并的一组 v2 资源包。
///
/// 每个连接在读取目录前开启只读事务，直到组合被丢弃；目录索引、模型和贴图因此读自同一批快照，
/// 制作工具在此期间提交的新版本不会只被一半的读取看到。同一路径只保留优先级最高的完整原件，
/// 被覆盖的原件不读取 BLOB。
pub struct PackSet {
    members: Vec<PackMember>,
    files: HashMap<String, usize>,
}

fn open_member(root: &Path) -> Result<PackMember, String> {
    open_input_member(PackInput::Disk(root))
}

fn open_input_member(input: PackInput<'_>) -> Result<PackMember, String> {
    let root = input.path();
    let conn = match input {
        PackInput::Disk(path) => open_readonly(path)?,
        PackInput::Embedded { label, bytes } => open_embedded_readonly(label, bytes)?,
    };
    let entries = list_entries_on(&conn, root)?;
    Ok(PackMember {
        root: root.to_path_buf(),
        conn,
        entries,
    })
}

impl PackSet {
    /// `strict` 时任一包无法打开即失败；否则隔离该包并记录原因。
    pub fn open(roots: &[PathBuf], strict: bool) -> Result<(Self, Vec<SkippedPack>), String> {
        let inputs: Vec<_> = roots.iter().map(|p| PackInput::Disk(p.as_path())).collect();
        Self::open_inputs(&inputs, strict)
    }

    pub fn open_inputs(
        inputs: &[PackInput<'_>],
        strict: bool,
    ) -> Result<(Self, Vec<SkippedPack>), String> {
        let mut members = Vec::new();
        let mut skipped = Vec::new();
        for &input in inputs {
            match open_input_member(input) {
                Ok(member) => members.push(member),
                Err(reason) if !strict => {
                    log::warn!("跳过资源包: {reason}");
                    skipped.push(SkippedPack {
                        root: input.path().to_path_buf(),
                        reason,
                    });
                }
                Err(reason) => return Err(reason),
            }
        }
        let mut set = Self {
            members,
            files: HashMap::new(),
        };
        set.reindex();
        Ok((set, skipped))
    }

    fn reindex(&mut self) {
        self.files.clear();
        for (i, member) in self.members.iter().enumerate() {
            for entry in &member.entries {
                self.files.insert(entry.name.clone(), i);
            }
        }
    }

    pub fn members(&self) -> &[PackMember] {
        &self.members
    }

    /// Strict release checks read all originals, including hidden files. Compare dimensions
    /// across packs only for winning paths, even if no block uses that set yet.
    pub(super) fn check_originals(&self) -> Result<(), String> {
        let mut sizes = HashMap::new();
        for (index, member) in self.members.iter().enumerate() {
            for (key, width) in check_member(member)? {
                if self.source(key) != Some(index) {
                    continue;
                }
                let (dir, _) = key.rsplit_once('/').unwrap();
                if let Some((other, previous)) = sizes.insert(dir, (key, width))
                    && previous != width
                {
                    return Err(format!(
                        "材质 `{dir}` 贴图尺寸冲突：`{}` 为 {previous}x{previous}，`{}` 为 {width}x{width}",
                        self.label(other),
                        self.label(key)
                    ));
                }
            }
        }
        Ok(())
    }

    /// 提供该逻辑路径最终生效原件的成员序号。
    pub fn source(&self, logical: &str) -> Option<usize> {
        self.files.get(logical).copied()
    }

    pub fn contains(&self, logical: &str) -> bool {
        self.files.contains_key(logical)
    }

    /// 标注最终来源，便于报告「这张图最终来自哪个包」。
    pub fn label(&self, logical: &str) -> String {
        match self.source(logical) {
            Some(i) => format!("{} -> {logical}", self.members[i].root.display()),
            None => logical.to_owned(),
        }
    }

    pub fn read(&self, logical: &str) -> Result<Vec<u8>, String> {
        let i = self
            .source(logical)
            .ok_or_else(|| format!("资源包组合中不存在 `{logical}`"))?;
        let member = &self.members[i];
        read_original_on(&member.conn, &member.root, logical)
    }

    /// 最终生效的方块模型：(方块名, 逻辑路径, 成员序号)，按路径排序。
    pub fn block_models(&self) -> Vec<(String, String, usize)> {
        let mut models: Vec<_> = self
            .files
            .iter()
            .filter_map(|(logical, &member)| {
                let block = logical
                    .strip_prefix("models/blocks/")?
                    .strip_suffix(".glb")?;
                Some((block.to_owned(), logical.clone(), member))
            })
            .collect();
        models.sort_by(|a, b| a.1.cmp(&b.1));
        models
    }

    pub(super) fn remove(&mut self, index: usize) -> PackMember {
        let member = self.members.remove(index);
        self.reindex();
        member
    }

    pub(super) fn models(&self) -> Result<block::ModelCatalog, PackError> {
        let mut overrides = Vec::new();
        for (name, logical, member) in self.block_models() {
            let bytes = self
                .checked_model(&name, &logical)
                .map_err(|reason| PackError::at(member, reason))?;
            overrides.push((name, bytes));
        }
        let refs: Vec<_> = overrides
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        block::ModelCatalog::prepare(&refs)
            .map_err(|e| format!("资源包组合中的模型无法同时安装: {e}").into())
    }

    fn checked_model(&self, block_name: &str, logical: &str) -> Result<Vec<u8>, String> {
        let label = self.label(logical);
        let bytes = self.read(logical)?;
        block::validate_glb_for_block(block_name, &bytes).map_err(|e| format!("{label}: {e}"))?;
        let images = block::inspect_glb_images(&bytes).map_err(|e| format!("{label}: {e}"))?;
        for (index, image) in images.into_iter().enumerate() {
            match image {
                block::GlbImage::Uri(uri) => {
                    let dep =
                        resolve_relative_uri(logical, &uri).map_err(|e| format!("{label}: {e}"))?;
                    if !self.contains(&dep) {
                        return Err(format!(
                            "{label}: 引用的图片 `{uri}`（{dep}）在资源包组合中不存在"
                        ));
                    }
                }
                block::GlbImage::EmbeddedPng(png) => {
                    validate_png_bytes(&format!("{label}#image{index}"), &png)?;
                }
            }
        }
        Ok(bytes)
    }
}

/// 所有方块模型位于 `models/blocks/`，其相对图片 URI 均以该目录为基准。
pub fn resolve_block_model_uri(uri: &str) -> Result<String, String> {
    resolve_relative_uri("models/blocks/model.glb", uri)
}

/// 从指定的资源包组合导出一个模型及其相对 URI 依赖，保持同一相对目录。
/// 内嵌图片随 GLB 原件保留；不改写 GLB 内部引用；任一依赖缺失则不写出任何文件。
pub fn export_model_with_deps(
    roots: &[PathBuf],
    model: &str,
    output_dir: &Path,
) -> Result<Vec<ArchiveEntry>, String> {
    let (_, kind) = parse_logical_path(model)?;
    if !matches!(kind, AssetKind::BlockModel { .. }) {
        return Err(format!(
            "`{model}` 不是方块模型，需要 models/blocks/<方块>.glb"
        ));
    }
    let (set, _) = PackSet::open(roots, true)?;
    // Validate the effective combination before creating any output, without reopening the files.
    super::compile_snapshot(&set, &[]).map_err(|error| error.reason)?;
    let bytes = set.read(model)?;
    let images =
        block::inspect_glb_images(&bytes).map_err(|e| format!("{}: {e}", set.label(model)))?;
    let mut payload = vec![(model.to_owned(), bytes)];
    for image in images {
        let block::GlbImage::Uri(uri) = image else {
            continue;
        };
        let dep = resolve_relative_uri(model, &uri)?;
        if payload.iter().any(|(p, _)| *p == dep) {
            continue;
        }
        let bytes = set
            .read(&dep)
            .map_err(|e| format!("{model} 引用的 `{uri}` 无法导出: {e}"))?;
        validate_png_bytes(&set.label(&dep), &bytes)?;
        payload.push((dep, bytes));
    }
    write_payload(output_dir, payload)
}

#[cfg(test)]
mod tests;
