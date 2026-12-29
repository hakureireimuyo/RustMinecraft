use super::*;

#[test]
fn six_face_order_survives_roster_refresh_and_duplicate_sync() {
    let tmp = TempDir::new("faces");
    let db = tmp.path().join("faces.sqlite");
    let faces = ["top", "bottom", "front", "back", "left", "right"];
    for (i, face) in faces.iter().enumerate() {
        let name = format!("mat_{i}");
        pack::import_staged(
            &db,
            &[StagedFile {
                logical_path: format!("textures/{name}/basecolor.png"),
                bytes: encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([i as u8, 2, 3]))),
            }],
        )
        .unwrap();
        pack::set_block_faces(&db, "grass", &[(face, &name)]).unwrap();
    }
    let ids: Vec<_> = block::material_names().collect();
    for _ in 0..2 {
        assert_eq!(crate::texture::roster::sync(&db, &ids).unwrap().bound, 1);
    }
    let compiled = compile_packs(&[db], Selection::Strict).unwrap();
    let lib = &compiled.materials;
    assert_eq!(lib.report().bound_faces, 6);
    for (face, value) in [5, 4, 0, 1, 2, 3].into_iter().enumerate() {
        let layer = lib.faces[block::GRASS as usize * 6 + face].layer;
        assert_eq!(lib.colors[layer as usize][(0, 0)].0, [value, 2, 3, 255]);
    }
    assert_eq!(lib.faces[block::STONE as usize * 6].layer, 0);
}

#[test]
fn malformed_or_unregistered_bindings_cannot_be_silently_shipped() {
    let tmp = TempDir::new("bindings");
    let db = tmp.path().join("bad.sqlite");
    crate::texture::roster::sync(&db, &["stone", "unknown"]).unwrap();
    let check = || compile_packs(std::slice::from_ref(&db), Selection::Strict);
    assert!(check().is_ok(), "unbound unknown rows are only hints");
    let conn = Connection::open(&db).unwrap();
    for (sql, expected) in [
        (
            "UPDATE block_roster SET all_material='missing' WHERE block_id='unknown'",
            "unknown",
        ),
        (
            "INSERT INTO block_faces VALUES ('orphan','top','')",
            "orphan",
        ),
        (
            "DROP TABLE block_faces; CREATE TABLE block_faces(block_id,face,material);
          INSERT INTO block_faces VALUES ('stone','top',''), ('stone','top','')",
            "重复",
        ),
    ] {
        conn.execute_batch("PRAGMA foreign_keys=OFF; BEGIN")
            .unwrap();
        conn.execute_batch(sql).unwrap();
        let err = read_block_bindings(&conn, &db).err().unwrap();
        assert!(
            err.contains(expected) && err.contains("bad.sqlite"),
            "{err}"
        );
        conn.execute_batch("ROLLBACK").unwrap();
    }
    pack::set_block_all(&db, "stone", "missing").unwrap();
    let err = check().err().unwrap();
    assert!(
        err.contains("stone.right") && err.contains("textures/missing/basecolor.png"),
        "{err}"
    );
}

#[test]
fn incremental_map_needs_a_base_or_an_actual_gltf_reference() {
    let tmp = TempDir::new("incremental");
    let db = tmp.path().join("overlay.sqlite");
    let base = tmp.path().join("base.sqlite");
    let mut map = StagedFile {
        logical_path: "textures/granite/normal.png".into(),
        bytes: encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([128, 128, 255]))),
    };
    pack::import_staged(&db, std::slice::from_ref(&map)).unwrap();
    pack::check_pack(&db).unwrap();
    let roots = std::slice::from_ref(&db);
    let err = compile_packs(roots, Selection::Strict).err().unwrap();
    assert!(
        err.contains("overlay.sqlite") && err.contains("granite/basecolor.png"),
        "{err}"
    );
    let custom = standard("rock", |m| {
        m.normal = Some(ImageSource::Uri("../../textures/granite/normal.png".into()));
    });
    compile_strict(&block_names(), roots, &[custom]).unwrap();
    map.logical_path = "textures/granite/basecolor.png".into();
    pack::import_staged(&base, std::slice::from_ref(&map)).unwrap();
    let roots = [base, db];
    compile_packs(&roots, Selection::Strict).unwrap();
    map.bytes = encode_rgb(&RgbImage::from_pixel(32, 32, Rgb([1, 2, 3])));
    pack::import_staged(&roots[0], &[map]).unwrap();
    let err = compile_packs(&roots, Selection::Strict).err().unwrap();
    assert!(
        err.contains("尺寸冲突") && err.contains("base.sqlite") && err.contains("overlay.sqlite")
    );
}

#[test]
fn v1_alone_is_isolated_automatically_but_never_accepted_explicitly() {
    let tmp = TempDir::new("legacy");
    let db = tmp.path().join("materials.sqlite");
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE meta(key, value); INSERT INTO meta VALUES ('format_version','1')",
        )
        .unwrap();
    let roots = std::slice::from_ref(&db);
    let auto = compile_packs(roots, Selection::Runtime { explicit: None }).unwrap();
    assert_eq!(auto.materials.report().skipped_packs(), 1);
    assert_eq!(auto.materials.report().bound_faces, 0);
    for selection in [
        Selection::Strict,
        Selection::Runtime {
            explicit: Some(&db),
        },
    ] {
        let err = compile_packs(roots, selection).err().unwrap();
        assert!(err.contains("v1") && err.contains("备份"), "{err}");
    }
}
