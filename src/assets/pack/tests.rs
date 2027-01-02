use super::*;
use image::{ImageEncoder, Rgba, RgbaImage};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mc-pack-v2-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bundled_door_glb() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/content/models/door.glb");
    fs::read(path).unwrap()
}

fn sample_png_with_custom_chunk(size: u32, marker: &[u8]) -> Vec<u8> {
    let img = RgbaImage::from_fn(size, size, |x, y| {
        Rgba([(x * 7) as u8, (y * 11) as u8, 180, 255])
    });
    let mut raw = Vec::new();
    image::codecs::png::PngEncoder::new(&mut raw)
        .write_image(img.as_raw(), size, size, image::ExtendedColorType::Rgba8)
        .unwrap();
    // 在 IEND 之前插入自定义 tEXt 辅助块：若容器发生了解码重编码，该块必然丢失。
    let iend_offset = raw.len() - 12;
    assert_eq!(&raw[iend_offset + 4..iend_offset + 8], b"IEND");
    let mut payload = b"Comment\0".to_vec();
    payload.extend_from_slice(marker);
    let mut crc = flate2::Crc::new();
    crc.update(b"tEXt");
    crc.update(&payload);

    let mut out = Vec::with_capacity(raw.len() + 12 + payload.len());
    out.extend_from_slice(&raw[..iend_offset]);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(b"tEXt");
    out.extend_from_slice(&payload);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    out.extend_from_slice(&raw[iend_offset..]);
    out
}

#[test]
fn round_trips_glb_and_png_byte_for_byte_without_reencoding() {
    let tmp = TempDir::new("roundtrip");
    let input = tmp.path().join("input");
    let glb_rel = "models/blocks/door.glb";
    let png_rel = "textures/timber/basecolor.png";
    fs::create_dir_all(input.join("models/blocks")).unwrap();
    fs::create_dir_all(input.join("textures/timber")).unwrap();

    let door_bytes = bundled_door_glb();
    let png_bytes = sample_png_with_custom_chunk(16, b"authoring-original-bytes-v2");
    fs::write(input.join(glb_rel), &door_bytes).unwrap();
    fs::write(input.join(png_rel), &png_bytes).unwrap();

    let pack = tmp.path().join("pack.sqlite");
    let imported = import_from_disk(&pack, &input, None).unwrap();
    assert_eq!(
        imported,
        vec![
            ArchiveEntry {
                name: glb_rel.into(),
                size: door_bytes.len(),
            },
            ArchiveEntry {
                name: png_rel.into(),
                size: png_bytes.len(),
            },
        ]
    );

    let listed = list_entries(&pack).unwrap();
    assert_eq!(listed, imported);
    assert_eq!(check_pack(&pack).unwrap(), imported);

    assert_eq!(read_original(&pack, glb_rel).unwrap(), door_bytes);
    assert_eq!(read_original(&pack, png_rel).unwrap(), png_bytes);

    // 核对底层 SQLAR 元数据严格符合未压缩普通文件约定。
    let conn = open_readonly(&pack).unwrap();
    let (mode, mtime, sz, len): (i64, i64, i64, i64) = conn
        .query_row(
            "SELECT mode, mtime, sz, length(data) FROM sqlar WHERE name = ?1",
            [png_rel],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(mode, REGULAR_FILE_MODE);
    assert_eq!(mtime, 0);
    assert_eq!(sz, png_bytes.len() as i64);
    assert_eq!(len, sz);
    drop(conn);

    let out = tmp.path().join("out");
    let exported = export_originals(&pack, &out, None).unwrap();
    assert_eq!(exported, imported);
    assert_eq!(fs::read(out.join(glb_rel)).unwrap(), door_bytes);
    assert_eq!(fs::read(out.join(png_rel)).unwrap(), png_bytes);

    // 重复导出到已有文件的目录必须拒绝覆盖。
    assert!(export_originals(&pack, &out, Some(glb_rel)).is_err());

    let single_out = tmp.path().join("single");
    let one = export_originals(&pack, &single_out, Some(png_rel)).unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(fs::read(single_out.join(png_rel)).unwrap(), png_bytes);
    assert!(!single_out.join(glb_rel).exists());
}

#[test]
fn rejects_invalid_logical_paths_and_resolves_or_blocks_relative_uris() {
    for bad in [
        "",
        "/models/blocks/door.glb",
        "models/blocks/door.glb/",
        "models//blocks/door.glb",
        "models/./blocks/door.glb",
        "models/../blocks/door.glb",
        r"models\blocks\door.glb",
        "C:models/blocks/door.glb",
        "models/blocks/door.mcmodel",
        "models/blocks/unknown_block.glb",
        "models/blocks/water.glb",
        "models/blocks/Door.glb",
        "textures/Timber/basecolor.png",
        "textures/con/basecolor.png",
        "textures/timber/albedo.png",
        "textures/timber/.hidden.png",
        "other/timber/basecolor.png",
    ] {
        assert!(parse_logical_path(bad).is_err(), "should reject `{bad}`");
    }

    assert_eq!(
        resolve_relative_uri(
            "models/blocks/door.glb",
            "../../textures/timber/basecolor.png"
        )
        .unwrap(),
        "textures/timber/basecolor.png"
    );
    for bad_uri in [
        "",
        "../../../textures/timber/basecolor.png",
        "/textures/timber/basecolor.png",
        "file:///textures/timber/basecolor.png",
        "https://example.com/basecolor.png",
        "../../textures/timber/basecolor.png?v=1",
        "../../textures/timber/basecolor.png#mip",
        "../../textures/timber/base%20color.png",
        r"..\..\textures\timber\basecolor.png",
        "../blocks/bench.glb",
    ] {
        assert!(
            resolve_relative_uri("models/blocks/door.glb", bad_uri).is_err(),
            "should reject URI `{bad_uri}`"
        );
    }
}

#[test]
fn rejects_fake_extensions_truncated_media_apng_and_mismatched_resolutions() {
    let tmp = TempDir::new("media");
    let pack = tmp.path().join("bad.sqlite");
    let door = bundled_door_glb();
    let png16 = sample_png_with_custom_chunk(16, b"16");
    let png32 = sample_png_with_custom_chunk(32, b"32");

    // 伪后缀：GLB 字节冒充 PNG，或 PNG 字节冒充 GLB。
    assert!(
        import_staged(
            &pack,
            &[StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: door.clone(),
            }]
        )
        .is_err()
    );
    assert!(
        !pack.exists(),
        "failed initial import must not leave an empty pack"
    );

    assert!(
        import_staged(
            &pack,
            &[StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: png16.clone(),
            }]
        )
        .is_err()
    );

    // 逐字节截断、尾随多余字节、CRC 翻转与不支持的非 2 幂尺寸（如 24x24）。
    for cut in 0..png16.len() {
        assert!(
            validate_png_bytes("textures/timber/basecolor.png", &png16[..cut]).is_err(),
            "PNG truncated at {cut}/{} should fail",
            png16.len()
        );
    }
    let mut trailing = png16.clone();
    trailing.push(0);
    assert!(validate_png_bytes("textures/timber/basecolor.png", &trailing).is_err());
    let mut corrupted = png16.clone();
    let mid = corrupted.len() / 2;
    corrupted[mid] ^= 0x01;
    assert!(
        import_staged(
            &pack,
            &[StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: corrupted,
            }]
        )
        .is_err()
    );

    // 含有效 CRC 的 acTL 动画控制块的 APNG 必须拒绝。
    let mut apng = png16.clone();
    let iend = apng.len() - 12;
    let actl_payload = [0u8, 0, 0, 2, 0, 0, 0, 0];
    let mut crc = flate2::Crc::new();
    crc.update(b"acTL");
    crc.update(&actl_payload);
    let mut fake_actl = Vec::new();
    fake_actl.extend_from_slice(&8u32.to_be_bytes());
    fake_actl.extend_from_slice(b"acTL");
    fake_actl.extend_from_slice(&actl_payload);
    fake_actl.extend_from_slice(&crc.sum().to_be_bytes());
    apng.splice(iend..iend, fake_actl);
    assert!(validate_png_bytes("textures/timber/basecolor.png", &apng).is_err());

    let img24 = RgbaImage::from_pixel(24, 24, Rgba([100, 100, 100, 255]));
    let mut png24 = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png24)
        .write_image(img24.as_raw(), 24, 24, image::ExtendedColorType::Rgba8)
        .unwrap();
    assert!(
        import_staged(
            &pack,
            &[StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: png24,
            }]
        )
        .is_err()
    );

    // 同一材质下两张 PNG 分辨率不一致（16 vs 32）拒绝导入。
    assert!(
        import_staged(
            &pack,
            &[
                StagedFile {
                    logical_path: "textures/timber/basecolor.png".into(),
                    bytes: png16.clone(),
                },
                StagedFile {
                    logical_path: "textures/timber/normal.png".into(),
                    bytes: png32.clone(),
                },
            ]
        )
        .is_err()
    );
    assert!(!pack.exists());
}

#[test]
fn rolls_back_entire_batch_on_last_item_error_or_commit_failure() {
    let tmp = TempDir::new("rollback");
    let pack = tmp.path().join("atomic.sqlite");
    let png16_a = sample_png_with_custom_chunk(16, b"v1");
    let png16_b = sample_png_with_custom_chunk(16, b"v2");
    let png32 = sample_png_with_custom_chunk(32, b"mismatch");

    import_staged(
        &pack,
        &[StagedFile {
            logical_path: "textures/timber/basecolor.png".into(),
            bytes: png16_a.clone(),
        }],
    )
    .unwrap();

    // 批次第一项尝试更新 basecolor 并新增 door.glb，最后一项 normal.png 与既有/新材质尺寸冲突。
    let err = import_staged(
        &pack,
        &[
            StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: bundled_door_glb(),
            },
            StagedFile {
                logical_path: "textures/timber/normal.png".into(),
                bytes: png32,
            },
        ],
    );
    assert!(err.is_err());
    assert_eq!(list_entries(&pack).unwrap().len(), 1);
    assert_eq!(
        read_original(&pack, "textures/timber/basecolor.png").unwrap(),
        png16_a
    );

    // 注入数据库写入完成后的事务钩子错误，验证已执行的 INSERT/UPDATE 完整回滚。
    let err = import_staged_with_hook(
        &pack,
        &[
            StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: png16_b,
            },
            StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: bundled_door_glb(),
            },
        ],
        |_| Err("simulated disk/commit failure".into()),
    );
    assert!(err.is_err());
    assert_eq!(list_entries(&pack).unwrap().len(), 1);
    assert_eq!(
        read_original(&pack, "textures/timber/basecolor.png").unwrap(),
        png16_a
    );
}

#[test]
fn rejects_v1_packs_foreign_databases_compressed_sqlar_rows_and_symlinks() {
    let tmp = TempDir::new("tamper");

    // A real v1 database has a version but no SQLAR table.
    let v1_path = tmp.path().join("old.sqlite");
    Connection::open(&v1_path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta VALUES ('format_version','1'),('kind','pack');",
        )
        .unwrap();
    let v1_before = fs::read(&v1_path).unwrap();
    let v1_err = list_entries(&v1_path).unwrap_err();
    assert!(v1_err.contains("v1") && v1_err.contains("备份") && v1_err.contains("pack import"));
    assert!(
        crate::texture::roster::sync(&v1_path, &["stone"])
            .unwrap_err()
            .contains("v1")
    );
    assert!(
        import_staged(
            &v1_path,
            &[StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: bundled_door_glb(),
            }]
        )
        .is_err()
    );
    assert_eq!(fs::read(&v1_path).unwrap(), v1_before);

    // 2. 只有 sqlar 表而无游戏 meta 表的通用归档不能冒充游戏资源包。
    let plain_sqlar = tmp.path().join("plain.sqlite");
    {
        let conn = Connection::open(&plain_sqlar).unwrap();
        conn.execute_batch(
            "CREATE TABLE sqlar(name TEXT PRIMARY KEY, mode INT, mtime INT, sz INT, data BLOB);",
        )
        .unwrap();
    }
    assert!(list_entries(&plain_sqlar).is_err());

    // 3. 篡改 v2 包内的 sqlar 行：压缩行（sz > length(data)）、目录 mode、大小写折叠冲突。
    let tampered = tmp.path().join("tampered.sqlite");
    let png = sample_png_with_custom_chunk(16, b"ok");
    import_staged(
        &tampered,
        &[StagedFile {
            logical_path: "textures/timber/basecolor.png".into(),
            bytes: png.clone(),
        }],
    )
    .unwrap();
    {
        let conn = Connection::open(&tampered).unwrap();
        conn.execute(
            "UPDATE sqlar SET sz = sz + 16 WHERE name = 'textures/timber/basecolor.png'",
            [],
        )
        .unwrap();
    }
    assert!(list_entries(&tampered).unwrap_err().contains("不一致"));
    assert!(read_original(&tampered, "textures/timber/basecolor.png").is_err());
    {
        let conn = Connection::open(&tampered).unwrap();
        conn.execute(
            "UPDATE sqlar SET sz = length(data), mode = ?1 WHERE name = 'textures/timber/basecolor.png'",
            [0o040755i64],
        )
        .unwrap();
    }
    assert!(list_entries(&tampered).unwrap_err().contains("普通文件"));

    // 4. 符号链接在导入和导出两侧均被拦截，不能越出目标目录。
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = tmp.path().join("outside.png");
        fs::write(&outside, &png).unwrap();
        let src_dir = tmp.path().join("symlink_in");
        fs::create_dir_all(src_dir.join("textures/timber")).unwrap();
        symlink(&outside, src_dir.join("textures/timber/basecolor.png")).unwrap();
        let sym_pack = tmp.path().join("sym.sqlite");
        assert!(import_from_disk(&sym_pack, &src_dir, None).is_err());

        let clean_pack = tmp.path().join("clean.sqlite");
        import_staged(
            &clean_pack,
            &[StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: png,
            }],
        )
        .unwrap();
        let escape_target = tmp.path().join("escaped_dir");
        fs::create_dir_all(&escape_target).unwrap();
        let out_dir = tmp.path().join("symlink_out");
        fs::create_dir_all(&out_dir).unwrap();
        symlink(&escape_target, out_dir.join("textures")).unwrap();
        assert!(export_originals(&clean_pack, &out_dir, None).is_err());
        assert!(!escape_target.join("timber/basecolor.png").exists());
    }
}

#[test]
fn embedded_packs_mount_zero_copy_in_memory_and_overlay_with_disk_packs() {
    let tmp = TempDir::new("embedded_pack");
    let base_file = tmp.path().join("base.sqlite");
    let overlay_file = tmp.path().join("overlay.sqlite");
    let png_a = sample_png_with_custom_chunk(16, b"embedded-base");
    let png_b = sample_png_with_custom_chunk(16, b"disk-overlay");
    let png_norm = sample_png_with_custom_chunk(16, b"embedded-normal");
    import_staged(
        &base_file,
        &[
            StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: png_a.clone(),
            },
            StagedFile {
                logical_path: "textures/timber/normal.png".into(),
                bytes: png_norm.clone(),
            },
        ],
    )
    .unwrap();
    set_block_all(&base_file, "stone", "timber").unwrap();

    import_staged(
        &overlay_file,
        &[StagedFile {
            logical_path: "textures/timber/basecolor.png".into(),
            bytes: png_b.clone(),
        }],
    )
    .unwrap();

    let leaked: &'static [u8] = Box::leak(fs::read(&base_file).unwrap().into_boxed_slice());
    fs::remove_file(&base_file).unwrap();

    let label = Path::new("embedded://assets/pbr/0000.sqlite");
    let inputs = [
        PackInput::Embedded {
            label,
            bytes: leaked,
        },
        PackInput::Disk(&overlay_file),
    ];
    let compiled =
        crate::assets::compile_inputs(&inputs, crate::assets::Selection::Strict).unwrap();
    assert!(compiled.materials.report().loaded_packs().count() == 2);

    let (set, skipped) = PackSet::open_inputs(&inputs, true).unwrap();
    assert!(skipped.is_empty());
    assert_eq!(
        set.read("textures/timber/basecolor.png").unwrap(),
        png_b,
        "disk pack should overlay embedded pack"
    );
    assert_eq!(
        set.read("textures/timber/normal.png").unwrap(),
        png_norm,
        "embedded pack files not overridden remain readable from memory"
    );

    let bad_label = Path::new("embedded://assets/pbr/corrupt.sqlite");
    assert!(
        open_embedded_readonly(bad_label, b"not-a-sqlite-db")
            .unwrap_err()
            .contains("不是有效的 SQLite 数据库")
    );
}
