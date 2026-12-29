use super::*;
use crate::world::block;
use rusqlite::params;

fn block_names() -> Vec<&'static str> {
    block::names().collect()
}

fn temp_db(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "mc-mat-db-{label}-{}-{}.sqlite",
        std::process::id(),
        getrandom::u32().unwrap_or(0)
    ))
}

const DEFAULT_CHANNELS: [(&str, &[u8]); 9] = [
    ("color", &[128, 128, 128]),
    ("opacity", &[255]),
    ("normal_xy", &[128, 128]),
    ("ao", &[255]),
    ("height", &[128]),
    ("roughness", &[128]),
    ("metallic", &[0]),
    ("f0", &[10]),
    ("emissive", &[0]),
];

fn insert_constant_material(
    conn: &Connection,
    name: &str,
    resolution: u32,
    overrides: &[(&str, &[u8])],
) {
    conn.execute(
        "INSERT INTO materials (name, resolution) VALUES (?1, ?2)",
        params![name, resolution],
    )
    .unwrap();
    for &(channel, neutral) in &DEFAULT_CHANNELS {
        let value = overrides
            .iter()
            .find(|&&(k, _)| k == channel)
            .map_or(neutral, |&(_, v)| v);
        let state = if value == neutral {
            "default"
        } else {
            "constant"
        };
        conn.execute(
            "INSERT INTO material_channels (material, channel, state, const_value, data_blob)
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![name, channel, state, value],
        )
        .unwrap();
    }
}

fn set_textured_channel(conn: &Connection, material: &str, channel: &str, raw_grid: &[u8]) {
    let blob = schema::compress_grid(raw_grid).unwrap();
    conn.execute(
        "UPDATE material_channels SET state = 'texture', data_blob = ?1
         WHERE material = ?2 AND channel = ?3",
        params![blob, material, channel],
    )
    .unwrap();
}

#[test]
fn mesh_slots_can_reuse_a_face_or_reference_an_unbound_material() {
    let path = temp_db("blade");
    let conn = Connection::open(&path).unwrap();
    schema::init_or_verify_writable(&conn, &path, "pack").unwrap();
    for name in ["iron", "edge"] {
        insert_constant_material(&conn, name, 16, &[("color", &[90, 120, 160])]);
    }
    conn.execute(
        "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
         VALUES ('stone', 0, 'all', 'iron')",
        [],
    )
    .unwrap();
    drop(conn);
    let lib = MaterialLibrary::with_mesh_slots(
        &["stone"],
        vec![path.clone()],
        &[
            block::MeshMaterial::named("iron"),
            block::MeshMaterial::named("edge"),
        ],
    );
    assert_eq!(lib.faces.len(), 8);
    assert_eq!(lib.faces[0].layer, lib.faces[6].layer);
    assert_ne!(lib.faces[6].layer, lib.faces[7].layer);
    assert_eq!(lib.report.layers, 3);
    assert_eq!(lib.report.fallback_faces, 0);
    let _ = std::fs::remove_file(path);
}

#[test]
fn overlay_resolves_face_materials_from_sqlite_without_duplicating_shared_layers() {
    let db_path = temp_db("faces");
    let conn = Connection::open(&db_path).unwrap();
    schema::init_or_verify_writable(&conn, &db_path, "pack").unwrap();

    for (i, face) in ["top", "bottom", "front", "back", "left", "right"]
        .iter()
        .enumerate()
    {
        let mat = format!("mat_{i}");
        insert_constant_material(&conn, &mat, 16, &[("color", &[i as u8, 2, 3])]);
        set_textured_channel(&conn, &mat, "height", &vec![45u8; 16 * 16]);
        if i == 0 {
            conn.execute(
                "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
                 VALUES ('grass', 0, 'faces', '')",
                [],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', ?1, ?2)",
            params![*face, mat],
        )
        .unwrap();
    }
    // Unbound roster entries must not override or allocate layers.
    conn.execute(
        "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
         VALUES ('dirt', 1, 'all', '')",
        [],
    )
    .unwrap();
    drop(conn);

    let library = MaterialLibrary::from_roots(&block_names(), vec![db_path.clone()]);
    let _ = std::fs::remove_file(db_path);

    let binding = |b, face: usize| library.faces[b as usize * 6 + face];
    // FACE_NAMES = [right(5), left(4), top(0), bottom(1), front(2), back(3)]
    for (face, number) in [5u8, 4, 0, 1, 2, 3].into_iter().enumerate() {
        let m = binding(block::GRASS, face);
        assert_eq!(
            library.colors[m.layer as usize][(0, 0)].0,
            [number, 2, 3, 255]
        );
        assert_eq!(
            library.normals[m.layer as usize][(0, 0)].0,
            [128, 128, 255, 45]
        );
        assert_eq!((m.height, m.normal_ao, m.resolution), (1, 0, 16));
    }
    assert_eq!(binding(block::DIRT, 0).layer, 0);
    assert_eq!(binding(block::STONE, 0).layer, 0);
}

#[test]
fn clean_checkout_needs_no_material_pack() {
    let library = MaterialLibrary::from_roots(&block_names(), Vec::new());
    let base = block::INFO.len() * 6;
    let slots = &block::mesh_library().materials;
    assert_eq!(library.faces.len(), base + slots.len());
    let torch = library.faces[base + slots.iter().position(|s| s.name == "torch").unwrap()].layer;
    let mask = &library.surfaces[torch as usize];
    assert!(
        mask.enumerate_pixels()
            .all(|(_, y, p)| p[3] == if y < 4 { 255 } else { 0 })
    );
    for (id, faces) in library.faces[..base].chunks_exact(6).enumerate() {
        let special = block::accepts_opacity(id as block::BlockId);
        assert!(
            faces
                .iter()
                .all(|f| f.glass == block::is_glass(id as block::BlockId) as u32)
        );
        assert!(
            faces
                .iter()
                .all(|face| (face.layer != 0) == special && face.height == 0)
        );
    }
    let pixels =
        |id: block::BlockId| &library.colors[library.faces[id as usize * 6].layer as usize];
    let leaves = pixels(block::OAK_LEAVES);
    assert!(leaves.pixels().any(|p| p[3] == 0));
    assert!(leaves.pixels().any(|p| p[3] == 255));
    for id in [
        block::GLASS,
        block::ICE,
        block::RED_STAINED_GLASS,
        block::GREEN_STAINED_GLASS,
        block::BLUE_STAINED_GLASS,
    ] {
        assert!(pixels(id).pixels().all(|p| (1..255).contains(&p[3])));
    }
    let report = library.report();
    assert_eq!(report.total_faces, base + slots.len());
    assert_eq!(report.bound_faces, 0);
    assert_eq!(report.fallback_faces, report.total_faces);
    assert_eq!(report.missing_bindings, report.total_faces);
    assert_eq!(
        (report.failed_decodes, report.layers, report.tile_size),
        (0, 7 + slots.len(), 16)
    );
    assert!(report.packs.is_empty());
}

#[test]
fn broken_db_and_corrupt_channel_blob_are_isolated_without_aborting_lower_packs() {
    let root = std::env::temp_dir().join(format!(
        "mc-sqlite-report-{}-{}",
        std::process::id(),
        getrandom::u32().unwrap_or(0)
    ));
    std::fs::create_dir_all(&root).unwrap();

    let bad = root.join("bad.sqlite");
    std::fs::write(&bad, b"not sqlite").unwrap();

    let valid = root.join("base.sqlite");
    {
        let conn = Connection::open(&valid).unwrap();
        schema::init_or_verify_writable(&conn, &valid, "pack").unwrap();
        insert_constant_material(&conn, "mat", 16, &[("color", &[1, 2, 3])]);
        conn.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
             VALUES ('grass', 0, 'faces', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', 'top', 'mat')",
            [],
        )
        .unwrap();
    }

    let broken = root.join("overlay.sqlite");
    {
        let conn = Connection::open(&broken).unwrap();
        schema::init_or_verify_writable(&conn, &broken, "pack").unwrap();
        insert_constant_material(&conn, "mat", 16, &[]);
        // Truncated/invalid zlib bytes in higher-priority overlay pack.
        conn.execute(
            "UPDATE material_channels SET state = 'texture', data_blob = X'1234'
             WHERE material = 'mat' AND channel = 'color'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
             VALUES ('grass', 0, 'faces', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', 'top', 'mat')",
            [],
        )
        .unwrap();
    }

    let library =
        MaterialLibrary::from_roots(&block_names(), vec![bad, valid.clone(), broken.clone()]);
    let report = library.report();
    assert_eq!(report.packs.len(), 3);
    assert!(matches!(report.packs[0].status, PackStatus::Skipped(_)));
    assert_eq!(
        report.bound_faces, 1,
        "broken overlay pack must fall back to base.sqlite"
    );
    assert_eq!(report.failed_decodes, 0);
    let top = library.faces[block::GRASS as usize * 6 + 2];
    assert_eq!(library.colors[top.layer as usize][(0, 0)].0, [1, 2, 3, 255]);

    let broken_only = MaterialLibrary::from_roots(&block_names(), vec![broken]);
    assert_eq!(broken_only.report().failed_decodes, 1);
    assert_eq!(broken_only.report().bound_faces, 0);
    assert_eq!(broken_only.faces[block::GRASS as usize * 6 + 2].layer, 0);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn discovery_and_explicit_sqlite_pack_preserve_overlay_order_and_full_surface_range() {
    let root = std::env::temp_dir().join(format!(
        "mc-sqlite-layout-{}-{}",
        std::process::id(),
        getrandom::u32().unwrap_or(0)
    ));
    let assets = root.join("assets");
    let pbr = assets.join("pbr");
    std::fs::create_dir_all(&pbr).unwrap();

    let default_db = pbr.join("materials.sqlite");
    {
        let conn = Connection::open(&default_db).unwrap();
        schema::init_or_verify_writable(&conn, &default_db, "pack").unwrap();
        // Verify f0=250 and emissive=255 (no LabPBR 229/254 clamping) and +Y up -> wgpu +V down normal flip.
        insert_constant_material(
            &conn,
            "mat",
            32,
            &[
                ("color", &[9, 20, 30]),
                ("opacity", &[193]),
                ("normal_xy", &[97, 200]),
                ("ao", &[12]),
                ("height", &[255]),
                ("roughness", &[0]),
                ("metallic", &[255]),
                ("f0", &[250]),
                ("emissive", &[255]),
            ],
        );
        conn.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
             VALUES ('grass', 0, 'faces', '')",
            [],
        )
        .unwrap();
        for face in ["top", "front"] {
            conn.execute(
                "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', ?1, 'mat')",
                params![face],
            )
            .unwrap();
        }
    }

    let discovered = MaterialLibrary::load(&block_names(), &assets, None).unwrap();
    let empty_assets = root.join("empty");
    std::fs::create_dir_all(empty_assets.join("pbr")).unwrap();
    let explicit = MaterialLibrary::load(&block_names(), &empty_assets, Some(&default_db)).unwrap();
    assert_eq!(discovered.faces, explicit.faces);
    assert_eq!(discovered.colors, explicit.colors);
    assert_eq!(discovered.normals, explicit.normals);
    assert_eq!(discovered.surfaces, explicit.surfaces);

    let top = discovered.faces[block::GRASS as usize * 6 + 2];
    assert_eq!(
        discovered.colors[top.layer as usize][(1, 1)].0,
        [9, 20, 30, 193]
    );
    assert_eq!(
        discovered.normals[top.layer as usize][(1, 1)].0,
        [97, 55, 12, 255]
    );
    assert_eq!(
        discovered.surfaces[top.layer as usize][(1, 1)].0,
        [255, 250, 255, 255]
    );

    let overlay = root.join("overlay.sqlite");
    {
        let conn = Connection::open(&overlay).unwrap();
        schema::init_or_verify_writable(&conn, &overlay, "pack").unwrap();
        insert_constant_material(&conn, "mat2", 32, &[("color", &[90, 80, 70])]);
        conn.execute(
            "INSERT INTO block_roster (block_id, sort_order, mode, all_material)
             VALUES ('grass', 0, 'faces', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO block_faces (block_id, face, material) VALUES ('grass', 'front', 'mat2')",
            [],
        )
        .unwrap();
    }
    let mixed = MaterialLibrary::load(&block_names(), &assets, Some(&overlay)).unwrap();
    let top_layer = mixed.faces[block::GRASS as usize * 6 + 2].layer as usize;
    let front_layer = mixed.faces[block::GRASS as usize * 6 + 4].layer as usize;
    assert_eq!(mixed.colors[top_layer][(0, 0)].0, [9, 20, 30, 193]);
    assert_eq!(mixed.colors[front_layer][(0, 0)].0, [90, 80, 70, 255]);

    let _ = std::fs::remove_dir_all(root);
}
