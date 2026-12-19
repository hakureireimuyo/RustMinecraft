    use super::*;
    use crate::world::block;

    fn block_names() -> Vec<&'static str> {
        block::names().collect()
    }

    #[test]
    fn overlay_resolves_export_ids_per_face_without_changing_other_blocks() {
        use serde_json::json;
        let path = std::env::temp_dir().join(format!(
            "mc-pack-{}-{}",
            std::process::id(),
            getrandom::u32().unwrap()
        ));
        std::fs::create_dir(&path).unwrap();
        let mut faces = HashMap::new();
        let mut sets = Vec::new();
        let mut exports = Vec::new();
        for (i, face) in ["top", "bottom", "front", "back", "left", "right"]
            .iter()
            .enumerate()
        {
            let key = format!("export-{i}");
            let material = format!("mat-{i}");
            faces.insert(*face, (key.clone(), material.clone()));
            sets.push(json!({ "name":material, "resolution":16, "channel_data":{
                "color":{"state":"constant","value":[i,2,3]}, "opacity":{"state":"default","value":255},
                "height":{"state":"texture"}, "ao":{"state":"default","value":255},
                "normal_xy":{"state":"default","value":[128,128]}, "smoothness":{"state":"default","value":75},
                "metallic":{"state":"default","value":0}, "f0":{"state":"default","value":10},
                "emissive":{"state":"default","value":0}
            }}));
            exports.push(json!({"file":key, "files":{"normal":"height.png"}}));
        }
        let bindings: HashMap<_, _> = faces.iter().map(|(f, (k, _))| (f, k)).collect();
        let names: HashMap<_, _> = faces.iter().map(|(f, (_, n))| (f, n)).collect();
        let blocks = json!({"format_version":2, "blocks":[{"id":"grass","name":"Display name","faces":names, "face_exports":bindings}]});
        let manifest = json!({"format_version":2, "texture_sets":sets, "exports":exports});
        std::fs::write(path.join("manifest.json"), manifest.to_string()).unwrap();
        std::fs::write(path.join("blocks.json"), blocks.to_string()).unwrap();
        RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 45]))
            .save(path.join("height.png"))
            .unwrap();
        let library = MaterialLibrary::from_roots(&block_names(), vec![path.clone()]);
        std::fs::remove_dir_all(path).unwrap();
        let binding = |block, face: usize| library.faces[block as usize * 6 + face];
        for (face, number) in [5, 4, 0, 1, 2, 3].into_iter().enumerate() {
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
        assert_ne!(
            binding(block::DIRT, 3).layer,
            binding(block::GRASS, 3).layer
        );
        assert_eq!(binding(block::DIRT, 3).height, 0);
        assert_eq!(
            binding(block::STONE, 0).layer,
            binding(block::STONE, 5).layer
        );
    }

    #[test]
    fn clean_checkout_needs_no_material_pack() {
        let library = MaterialLibrary::from_roots(&block_names(), Vec::new());
        assert_eq!(library.faces.len(), block::INFO.len() * 6);
        assert!(
            library
                .faces
                .iter()
                .all(|face| face.layer == 0 && face.height == 0)
        );
        let colors: std::collections::HashSet<_> = library.faces.chunks_exact(6)
            .map(|faces| faces[2].fallback)
            .collect();
        assert_eq!(colors.len(), block::INFO.len());
        let red_sand = &library.faces[block::RED_SAND as usize * 6..][..6];
        assert!(red_sand.iter().all(|face| face.fallback == red_sand[0].fallback));
        assert_eq!(library.colors[0][(0, 0)].0, [128, 128, 128, 255]);
    }

    fn temp_pack(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mc-{label}-{}-{}",
            std::process::id(),
            getrandom::u32().unwrap()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn constant_pack_json(color: [u8; 3], faces: &[&str]) -> (String, String) {
        let mut face_names = HashMap::new();
        let mut face_exports = HashMap::new();
        for face in faces {
            face_names.insert((*face).to_string(), "mat".to_string());
            face_exports.insert((*face).to_string(), Some("exp".to_string()));
        }
        let blocks = serde_json::json!({
            "format_version": 2,
            "blocks": [{ "id": "grass", "faces": face_names, "face_exports": face_exports }]
        });
        let manifest = serde_json::json!({
            "format_version": 2,
            "texture_sets": [{
                "name": "mat",
                "resolution": 16,
                "channel_data": {
                    "color": {"state": "constant", "value": color},
                    "opacity": {"state": "default", "value": 255},
                    "height": {"state": "default", "value": 128},
                    "ao": {"state": "default", "value": 255},
                    "normal_xy": {"state": "default", "value": [128, 128]},
                    "smoothness": {"state": "default", "value": 75},
                    "metallic": {"state": "default", "value": 0},
                    "f0": {"state": "default", "value": 10},
                    "emissive": {"state": "default", "value": 0}
                }
            }],
            "exports": [{"file": "exp", "files": {}}]
        });
        (blocks.to_string(), manifest.to_string())
    }

    #[test]
    fn missing_material_pack_reports_all_faces_as_unbound() {
        let library = MaterialLibrary::from_roots(&block_names(), Vec::new());
        let report = library.report();
        assert_eq!(report.total_faces, block::INFO.len() * 6);
        assert_eq!(report.bound_faces, 0);
        assert_eq!(report.fallback_faces, report.total_faces);
        assert_eq!(report.missing_bindings, report.total_faces);
        assert_eq!((report.failed_decodes, report.layers, report.tile_size), (0, 1, 1));
        assert!(report.packs.is_empty());
    }

    #[test]
    fn broken_manifest_and_missing_texture_are_reported_without_aborting_other_packs() {
        let root = temp_pack("material-report");
        let bad = root.join("bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("blocks.json"), "{").unwrap();
        std::fs::write(bad.join("manifest.json"), "{}").unwrap();

        let broken = root.join("broken");
        std::fs::create_dir(&broken).unwrap();
        let (blocks, mut manifest): (String, String) =
            constant_pack_json([200, 10, 20], &["top"]);
        manifest = manifest.replace(r#""state":"constant","value":[200,10,20]"#, r#""state":"texture""#);
        std::fs::write(broken.join("blocks.json"), blocks).unwrap();
        std::fs::write(broken.join("manifest.json"), manifest).unwrap();

        let valid = root.join("valid");
        std::fs::create_dir(&valid).unwrap();
        let (blocks, manifest) = constant_pack_json([1, 2, 3], &["top"]);
        std::fs::write(valid.join("blocks.json"), blocks).unwrap();
        std::fs::write(valid.join("manifest.json"), manifest).unwrap();

        let library =
            MaterialLibrary::from_roots(&block_names(), vec![bad, broken, valid.clone()]);
        std::fs::remove_dir_all(&root).unwrap();

        let report = library.report();
        assert_eq!(report.packs.len(), 3);
        assert!(matches!(report.packs[0].status, PackStatus::Skipped(_)));
        assert_eq!(report.packs[2].root, valid);
        assert_eq!(report.packs[2].bound_faces, 1);
        assert_eq!(report.layers, 2);

        assert_eq!(report.bound_faces, 1, "broken pack 不应遮住较低优先级的有效包");
        assert_eq!(report.failed_decodes, 0);
        assert_eq!(report.fallback_faces, report.total_faces - 1);
        let top = library.faces[block::GRASS as usize * 6 + 2];
        assert_eq!(library.colors[top.layer as usize][(0, 0)].0, [1, 2, 3, 255]);

        // 删除有效包后，只有坏贴图的包会以「解码失败」回退，而不是算成没有绑定。
        let root = temp_pack("material-fallback");
        let (blocks, manifest): (String, String) =
            constant_pack_json([200, 10, 20], &["top"]);
        let manifest =
            manifest.replace(r#""state":"constant","value":[200,10,20]"#, r#""state":"texture""#);
        std::fs::write(root.join("blocks.json"), blocks).unwrap();
        std::fs::write(root.join("manifest.json"), manifest).unwrap();
        let library = MaterialLibrary::from_roots(&block_names(), vec![root.clone()]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(library.report().failed_decodes, 1);
        assert_eq!(library.report().bound_faces, 0);
        assert_eq!(library.faces[block::GRASS as usize * 6 + 2].layer, 0);
    }

    #[test]
    fn discovery_and_explicit_pack_bind_faces_identically_and_overlay_order_is_preserved() {
        let root = temp_pack("material-layout");
        let assets = root.join("assets");
        let exports = assets.join("pbr").join("exports");
        std::fs::create_dir_all(&exports).unwrap();
        let (blocks, manifest) = constant_pack_json([9, 20, 30], &["top", "front"]);
        std::fs::write(exports.join("blocks.json"), blocks).unwrap();
        std::fs::write(exports.join("manifest.json"), manifest).unwrap();

        let discovered = MaterialLibrary::load(&block_names(), &assets, None).unwrap();
        let empty_assets = root.join("empty");
        std::fs::create_dir_all(empty_assets.join("pbr")).unwrap();
        let explicit =
            MaterialLibrary::load(&block_names(), &empty_assets, Some(&exports)).unwrap();
        assert_eq!(discovered.faces, explicit.faces);
        assert_eq!(discovered.colors, explicit.colors);
        assert_eq!(discovered.normals, explicit.normals);
        assert_eq!(discovered.surfaces, explicit.surfaces);
        assert_eq!(discovered.report().bound_faces, 2);
        assert_eq!(explicit.report().bound_faces, 2);
        let discovered_report = discovered.report();
        assert_eq!(discovered_report.loaded_packs().count(), 1);
        assert_eq!(discovered_report.loaded_packs().next().unwrap().root, exports);

        let overlay = root.join("overlay");
        std::fs::create_dir_all(&overlay).unwrap();
        let (blocks, manifest) = constant_pack_json([90, 80, 70], &["front"]);
        std::fs::write(overlay.join("blocks.json"), blocks).unwrap();
        std::fs::write(overlay.join("manifest.json"), manifest).unwrap();
        let mixed = MaterialLibrary::load(&block_names(), &assets, Some(&overlay)).unwrap();
        // 显式覆盖包最后加载，只覆盖它声明的面。
        let layered = MaterialLibrary::from_roots(&block_names(), vec![exports.clone(), overlay]);
        assert_eq!(mixed.faces, layered.faces);
        let top = layered.faces[block::GRASS as usize * 6 + 2];
        let front = layered.faces[block::GRASS as usize * 6 + 4];
        assert_eq!(layered.colors[top.layer as usize][(0, 0)].0, [9, 20, 30, 255]);
        assert_eq!(layered.colors[front.layer as usize][(0, 0)].0, [90, 80, 70, 255]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn constant_packed_channels_do_not_need_files() {
        let material: Material = serde_json::from_value(serde_json::json!({
            "name":"test", "resolution":32, "channel_data":{
                "color":{"state":"constant","value":[1,2,3]}, "opacity":{"state":"constant","value":193},
                "height":{"state":"constant","value":255}, "ao":{"state":"constant","value":0},
                "normal_xy":{"state":"constant","value":[97,174]}, "smoothness":{"state":"constant","value":153},
                "metallic":{"state":"constant","value":255}, "f0":{"state":"default","value":10},
                "emissive":{"state":"constant","value":127}
            }
        })).unwrap();
        let export = Export {
            file: "test".into(),
            files: HashMap::new(),
        };
        let tile = Tile::decode(Path::new("unused"), &export, &material).unwrap();
        assert_eq!(tile.color[(1, 1)].0, [1, 2, 3, 193]);
        assert_eq!(tile.normal[(1, 1)].0, [97, 174, 0, 255]);
        assert_eq!(tile.surface[(1, 1)].0, [153, 10, 255, 127]);
        assert!(tile.has_height && tile.has_normal_ao);
    }
