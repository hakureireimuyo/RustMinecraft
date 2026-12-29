use super::*;

const PNG: &str = "textures/walnut/basecolor.png";
const DOOR: &str = "models/blocks/door.glb";

fn wood(rgb: [u8; 3]) -> StagedFile {
    StagedFile {
        logical_path: PNG.into(),
        bytes: encode_rgb(&RgbImage::from_pixel(16, 16, Rgb(rgb))),
    }
}

fn door() -> StagedFile {
    StagedFile {
        logical_path: DOOR.into(),
        bytes: restyled_door("../../textures/walnut/basecolor.png", None),
    }
}

#[test]
fn explicit_alias_moves_an_existing_pack_to_the_end_once() {
    let tmp = TempDir::new("alias");
    let pbr = tmp.path().join("pbr");
    std::fs::create_dir(&pbr).unwrap();
    let base = pbr.join("base.sqlite");
    let local = pbr.join("local.sqlite");
    let alias = pbr.join("../pbr/base.sqlite");
    std::fs::write(&base, []).unwrap();
    std::fs::write(&local, []).unwrap();
    let found = crate::texture::discover_packs(tmp.path(), Some(&alias)).unwrap();
    assert_eq!(found, [local, alias]);
}

#[test]
fn failed_material_compile_can_retry_before_the_first_model_lookup() {
    // The rest of the suite reads the default global catalog in parallel. Run this test alone
    // in a fresh process, then exercise failure, repair and publication within that process.
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if !std::env::args_os().any(|arg| arg == name) {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let tmp = TempDir::new("retry");
    let db = tmp.path().join("door.sqlite");
    let prepare = || crate::assets::prepare_roots(vec![db.clone()], Some(&db));
    pack::import_staged(&db, &[door(), wood([200, 100, 50])]).unwrap();
    insert_raw(&db, PNG, b"bad PNG");
    let err = prepare().unwrap_err();
    assert!(err.contains("door.sqlite") && err.contains(PNG), "{err}");
    insert_raw(&db, PNG, &wood([120, 60, 30]).bytes);
    let lib = prepare().unwrap();
    let slots = &block::mesh_library().materials;
    let index = slots
        .iter()
        .position(|m| m.name == "timber" && m.standard().is_some())
        .unwrap();
    let layer = lib.faces[block::INFO.len() * 6 + index].layer;
    assert_eq!(lib.colors[layer as usize][(0, 0)].0, [120, 60, 30, 255]);
    assert!(prepare().unwrap_err().contains("已经初始化"));
}

#[test]
fn bad_texture_removes_the_entire_auto_pack_and_reselects_the_model() {
    let tmp = TempDir::new("isolate");
    let base = tmp.path().join("base.sqlite");
    let overlay = tmp.path().join("overlay.sqlite");
    pack::import_staged(&base, &[wood([120, 60, 30])]).unwrap();
    pack::set_block_all(&base, "stone", "walnut").unwrap();
    pack::import_staged(&overlay, &[door(), wood([10, 20, 30])]).unwrap();
    pack::set_block_faces(&overlay, "stone", &[("top", "")]).unwrap();
    insert_raw(&overlay, PNG, b"bad PNG");
    let roots = [base, overlay.clone()];
    let auto = compile_packs(&roots, Selection::Runtime { explicit: None }).unwrap();
    assert!(auto.overrides.is_empty());
    assert_eq!(auto.materials.report().loaded_packs().count(), 1);
    let top = auto.materials.faces[block::STONE as usize * 6 + 2].layer;
    assert_eq!(
        auto.materials.colors[top as usize][(0, 0)].0,
        [120, 60, 30, 255]
    );
    let explicit = Selection::Runtime {
        explicit: Some(&overlay),
    };
    assert!(compile_packs(&roots, explicit).err().unwrap().contains(PNG));
    assert!(compile_packs(&roots, Selection::Strict).is_err());
}

#[test]
fn conflicting_packs_are_not_silently_discarded() {
    let tmp = TempDir::new("conflict");
    let base = tmp.path().join("base.sqlite");
    let other = tmp.path().join("other.sqlite");
    pack::import_staged(&base, &[wood([10, 20, 30])]).unwrap();
    pack::set_block_all(&base, "stone", "walnut").unwrap();
    pack::import_staged(
        &other,
        &[StagedFile {
            logical_path: "textures/walnut/normal.png".into(),
            bytes: encode_rgb(&RgbImage::from_pixel(32, 32, Rgb([128, 128, 255]))),
        }],
    )
    .unwrap();
    let err = compile_packs(&[base, other], Selection::Runtime { explicit: None })
        .err()
        .unwrap();
    assert!(
        err.contains("base.sqlite") && err.contains("other.sqlite") && err.contains("尺寸冲突"),
        "{err}"
    );
}

#[test]
fn snapshot_keeps_bindings_and_pixels_together_across_wal_commit() {
    let tmp = TempDir::new("wal");
    let db = tmp.path().join("base.sqlite");
    pack::import_staged(&db, &[door(), wood([120, 60, 30])]).unwrap();
    pack::set_block_all(&db, "stone", "walnut").unwrap();
    let writer = Connection::open(&db).unwrap();
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    let (set, _) = PackSet::open(std::slice::from_ref(&db), true).unwrap();
    writer
        .execute_batch("BEGIN; UPDATE block_roster SET all_material = '';")
        .unwrap();
    let next = wood([10, 20, 30]).bytes;
    writer
        .execute(
            "UPDATE sqlar SET data = ?1, sz = length(?1) WHERE name = ?2",
            rusqlite::params![next, PNG],
        )
        .unwrap();
    writer.execute_batch("COMMIT").unwrap();
    let model = block::ModelCatalog::prepare(&[("door", &door().bytes)]).unwrap();
    let (lib, stats) = compile_set(&block_names(), &set, &[], model.materials()).unwrap();
    let layer = lib.faces[block::STONE as usize * 6].layer;
    assert_eq!(lib.colors[layer as usize][(0, 0)].0, [120, 60, 30, 255]);
    assert_eq!(stats.materials_decoded, 2);
    assert_eq!(
        stats.files_read, 1,
        "named set and model URI share the same PNG"
    );
    let now = compile_packs(&[db], Selection::Strict).unwrap();
    assert_eq!(now.materials.faces[block::STONE as usize * 6].layer, 0);
    assert!(
        now.materials
            .colors
            .iter()
            .any(|tile| tile[(0, 0)].0 == [10, 20, 30, 255])
    );
}
