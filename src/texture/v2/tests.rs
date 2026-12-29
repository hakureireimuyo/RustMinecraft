use super::*;
use crate::assets::pack::{self, StagedFile};
use crate::assets::{Selection, compile_packs};
use crate::texture::mipmap;
use image::{ExtendedColorType, GrayImage, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};
use std::sync::atomic::{AtomicUsize, Ordering};

mod release;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mc-tex-v2-{tag}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn block_names() -> Vec<&'static str> {
    block::names().collect()
}

fn encode_rgba(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

fn encode_rgb(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    out
}

fn encode_gray(img: &GrayImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::L8,
        )
        .unwrap();
    out
}

#[test]
fn compiles_six_standard_pngs_preserving_asymmetric_normal_orm_f0_alpha_and_chromatic_emissive() {
    let tmp = TempDir::new("channels");
    let db = tmp.path().join("pack.sqlite");

    // 1. basecolor.png：含半透明边缘（Alpha = 64 与 0），RGB 绝不能被预乘改写。
    let basecolor = RgbaImage::from_fn(16, 16, |x, y| {
        if x == 0 {
            Rgba([240, 20, 10, 0])
        } else if y == 0 {
            Rgba([200, 100, 50, 64])
        } else {
            Rgba([180, 40, 30, 255])
        }
    });
    // 2. normal.png：非对称法线（+X 偏右 190 不变，+Y 偏上 210 仅翻转一次为 45，+Z=220）。
    let normal = RgbImage::from_fn(16, 16, |x, _| {
        if x < 8 {
            Rgb([190, 210, 220])
        } else {
            Rgb([128, 128, 255])
        }
    });
    // 3. orm.png：R=AO(40), G=Roughness(0 -> 光滑度 255; 128 -> 光滑度 75), B=Metallic(250)。
    let orm = RgbImage::from_fn(16, 16, |_, y| {
        if y < 8 {
            Rgb([40, 0, 250])
        } else {
            Rgb([255, 128, 0])
        }
    });
    // 4. emissive.png：与红底色相完全不同的纯青蓝彩色发光 [0, 120, 255]，不能静默转灰或被红底染色。
    let emissive = RgbImage::from_pixel(16, 16, Rgb([0, 120, 255]));
    // 5. height.png 与 f0.png：独立线性灰度（height=200 != 128，f0=242 完整量程）。
    let height = GrayImage::from_pixel(16, 16, image::Luma([200]));
    let f0 = GrayImage::from_pixel(16, 16, image::Luma([242]));

    pack::import_staged(
        &db,
        &[
            StagedFile {
                logical_path: "textures/stained_panel/basecolor.png".into(),
                bytes: encode_rgba(&basecolor),
            },
            StagedFile {
                logical_path: "textures/stained_panel/normal.png".into(),
                bytes: encode_rgb(&normal),
            },
            StagedFile {
                logical_path: "textures/stained_panel/orm.png".into(),
                bytes: encode_rgb(&orm),
            },
            StagedFile {
                logical_path: "textures/stained_panel/emissive.png".into(),
                bytes: encode_rgb(&emissive),
            },
            StagedFile {
                logical_path: "textures/stained_panel/height.png".into(),
                bytes: encode_gray(&height),
            },
            StagedFile {
                logical_path: "textures/stained_panel/f0.png".into(),
                bytes: encode_gray(&f0),
            },
        ],
    )
    .unwrap();
    // 绑定到允许透明度的 glass，并让模型材质槽也引用同一套 stained_panel，验证共享层与只解码一次。
    pack::set_block_all(&db, "glass", "stained_panel").unwrap();

    let blocks = block_names();
    let custom = vec![
        MeshMaterial::named("stained_panel"),
        MeshMaterial::named("timber"),
    ];
    let (lib, stats) = compile_strict(&blocks, std::slice::from_ref(&db), &custom).unwrap();
    assert_eq!(stats.materials_decoded, 1);
    assert_eq!(stats.files_read, 6);

    let glass_face = lib.faces[block::GLASS as usize * 6];
    let mesh_slot = lib.faces[blocks.len() * 6];
    assert_eq!(
        glass_face.layer, mesh_slot.layer,
        "block faces and mesh slots must share the compiled GPU layer"
    );
    assert_eq!(
        (
            glass_face.height,
            glass_face.normal_ao,
            glass_face.resolution
        ),
        (1, 1, 16)
    );

    let layer = glass_face.layer as usize;
    // 验证 Alpha 未被预乘：x=0 (alpha=0) 和 y=0 (alpha=64) 的原始 RGB 原封不动保留。
    assert_eq!(lib.colors[layer][(0, 5)].0, [240, 20, 10, 0]);
    assert_eq!(lib.colors[layer][(3, 0)].0, [200, 100, 50, 64]);
    // 验证非对称法线与 AO/Height：R=+X(190), G=255-210(45，只翻一次), B=AO(40，未与 Roughness 互换), A=Height(200)。
    assert_eq!(lib.normals[layer][(2, 2)].0, [190, 45, 40, 200]);
    assert_eq!(lib.normals[layer][(12, 12)].0, [128, 128, 255, 200]);
    // 验证 ORM 与独立 F0：R=Smoothness(255 / 75), G=F0(242), B=Metallic(250 / 0)。
    assert_eq!(lib.surfaces[layer][(2, 2)].0, [255, 242, 250, 0]);
    assert_eq!(lib.surfaces[layer][(2, 12)].0, [75, 242, 0, 0]);
    // 验证真彩色自发光保留纯青蓝色相，不转灰、不乘红底。
    assert_eq!(lib.emissives[layer][(2, 2)].0, [0, 120, 255, 255]);

    // 验证四类 mipmap 链在非对称法线、半透明边缘与彩色发光上的过滤结果。
    let color_mips = mipmap::generate_kind(&lib.colors[layer], mipmap::Kind::Color);
    assert_eq!(color_mips[0][(3, 0)].0, [200, 100, 50, 64]);
    let normal_mips = mipmap::generate_kind(&lib.normals[layer], mipmap::Kind::NormalHeight);
    // 左半区法线在各级 mip 仍保持 +X > 128、+V < 128（方向一致不翻转）。
    assert!(normal_mips[1][(0, 0)].0[0] > 128 && normal_mips[1][(0, 0)].0[1] < 128);
    let emissive_mips = mipmap::generate_kind(&lib.emissives[layer], mipmap::Kind::Emissive);
    assert_eq!(emissive_mips.last().unwrap()[(0, 0)].0, [0, 120, 255, 255]);

    // 普通不透明方块（stone）绑定含透明像素的材质必须被严格检查拒绝。
    pack::set_block_all(&db, "stone", "stained_panel").unwrap();
    let err = compile_strict(&blocks, std::slice::from_ref(&db), &custom).unwrap_err();
    assert!(err.contains("stone") && err.contains("Alpha"));
}

#[test]
fn multi_pack_overlay_inherits_unmodified_maps_skips_overridden_blobs_and_honors_explicit_face_clear()
 {
    let tmp = TempDir::new("overlay");
    let base_db = tmp.path().join("base.sqlite");
    let wood_db = tmp.path().join("wood.sqlite");

    let old_wood = RgbImage::from_pixel(16, 16, Rgb([110, 70, 40]));
    let new_wood = RgbImage::from_pixel(16, 16, Rgb([210, 165, 95]));
    let wood_normal = RgbImage::from_pixel(16, 16, Rgb([160, 190, 230]));
    let wood_orm = RgbImage::from_pixel(16, 16, Rgb([200, 128, 12]));
    let stone_top = RgbImage::from_pixel(16, 16, Rgb([88, 92, 96]));

    pack::import_staged(
        &base_db,
        &[
            StagedFile {
                logical_path: "textures/timber/basecolor.png".into(),
                bytes: encode_rgb(&old_wood),
            },
            StagedFile {
                logical_path: "textures/timber/normal.png".into(),
                bytes: encode_rgb(&wood_normal),
            },
            StagedFile {
                logical_path: "textures/timber/orm.png".into(),
                bytes: encode_rgb(&wood_orm),
            },
            StagedFile {
                logical_path: "textures/granite/basecolor.png".into(),
                bytes: encode_rgb(&stone_top),
            },
        ],
    )
    .unwrap();
    pack::set_block_faces(
        &base_db,
        "stone",
        &[("top", "granite"), ("front", "timber")],
    )
    .unwrap();

    // wood.sqlite 只替换 timber/basecolor.png，并显式清空 stone.top（""），未声明 stone.front（继承下层 timber）。
    pack::import_staged(
        &wood_db,
        &[StagedFile {
            logical_path: "textures/timber/basecolor.png".into(),
            bytes: encode_rgb(&new_wood),
        }],
    )
    .unwrap();
    pack::set_block_faces(&wood_db, "stone", &[("top", "")]).unwrap();

    // 故意损坏 base.sqlite 里已被 wood.sqlite 覆盖的 timber/basecolor.png 数据内容（保持长度不变）：
    // 若枚举或合并误读取了被覆盖的底包 BLOB，校验将立即报错；按需读取胜出文件则完全不触碰底包该 BLOB。
    {
        let conn = Connection::open(&base_db).unwrap();
        let len: usize = conn
            .query_row(
                "SELECT sz FROM sqlar WHERE name = 'textures/timber/basecolor.png'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "UPDATE sqlar SET data = ?1 WHERE name = 'textures/timber/basecolor.png'",
            [vec![0xFFu8; len]],
        )
        .unwrap();
    }

    let blocks = block_names();
    let custom = vec![MeshMaterial::named("timber")];
    let (lib, stats) =
        compile_strict(&blocks, &[base_db.clone(), wood_db.clone()], &custom).unwrap();
    // 只应读取 3 个文件（wood 的 basecolor + base 的 normal + base 的 orm）；granite 因 stone.top 被清空也不读取！
    assert_eq!(stats.files_read, 3);
    assert_eq!(stats.materials_decoded, 1);

    // stone.top 被显式清空，必须回到 layer 0 内置回退，绝不能被下层 base.sqlite 补回 granite！
    let stone_top_binding = lib.faces[block::STONE as usize * 6 + 2];
    assert_eq!(stone_top_binding.layer, 0);

    // stone.front 继承绑定 timber，且与模型材质槽 timber 共用新木纹 + 底包继承的法线与 ORM。
    let stone_front_binding = lib.faces[block::STONE as usize * 6 + 4];
    let mesh_timber_binding = lib.faces[blocks.len() * 6];
    assert_ne!(stone_front_binding.layer, 0);
    assert_eq!(stone_front_binding.layer, mesh_timber_binding.layer);
    let timber_layer = stone_front_binding.layer as usize;
    assert_eq!(lib.colors[timber_layer][(0, 0)].0, [210, 165, 95, 255]);
    assert_eq!(lib.normals[timber_layer][(0, 0)].0, [160, 65, 200, 128]);
    assert_eq!(lib.surfaces[timber_layer][(0, 0)].0, [75, 10, 12, 0]);

    // 若覆盖包提供 32x32 的 basecolor.png 与底包继承的 16x16 normal.png 混合，严格校验必须失败。
    let conflict_db = tmp.path().join("conflict.sqlite");
    let wood_32 = RgbImage::from_pixel(32, 32, Rgb([200, 150, 80]));
    pack::import_staged(
        &conflict_db,
        &[StagedFile {
            logical_path: "textures/timber/basecolor.png".into(),
            bytes: encode_rgb(&wood_32),
        }],
    )
    .unwrap();
    let err = compile_strict(&blocks, &[base_db, conflict_db], &custom).unwrap_err();
    assert!(err.contains("尺寸冲突"));
}

// ---------------------------------------------------------------------------------------------
// 2C：标准 glTF 材质、模型覆盖与带依赖导出
// ---------------------------------------------------------------------------------------------

fn bundled(block_name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("crates/mc-content/models/{block_name}.glb")),
    )
    .unwrap()
}

/// Rewrite the JSON chunk of a GLB (and optionally append to BIN), keeping everything else.
fn restyle(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value, &mut Vec<u8>)) -> Vec<u8> {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let json_len = word(12);
    let mut doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    let at = 20 + json_len;
    let mut bin = if bytes.len() > at {
        bytes[at + 8..at + 8 + word(at)].to_vec()
    } else {
        Vec::new()
    };
    edit(&mut doc, &mut bin);
    doc["buffers"][0]["byteLength"] = serde_json::json!(bin.len());
    let mut text = serde_json::to_vec(&doc).unwrap();
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

fn push_json(doc: &mut serde_json::Value, key: &str, item: serde_json::Value) -> usize {
    if doc.get(key).is_none() {
        doc[key] = serde_json::json!([]);
    }
    let list = doc[key].as_array_mut().unwrap();
    list.push(item);
    list.len() - 1
}

/// The bundled door whose `timber` material now reads `uri` as its base color, optionally with
/// an embedded emissive PNG.
fn restyled_door(uri: &str, embedded_emissive: Option<&[u8]>) -> Vec<u8> {
    restyle(&bundled("door"), |doc, bin| {
        let image = push_json(doc, "images", serde_json::json!({"uri": uri}));
        let texture = push_json(doc, "textures", serde_json::json!({"source": image}));
        let m = doc["materials"]
            .as_array()
            .unwrap()
            .iter()
            .position(|m| m["name"] == "timber")
            .unwrap();
        doc["materials"][m]["pbrMetallicRoughness"]["baseColorTexture"] =
            serde_json::json!({"index": texture});
        if let Some(png) = embedded_emissive {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let views = doc["bufferViews"].as_array_mut().unwrap();
            views.push(
                serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": png.len()}),
            );
            let view = views.len() - 1;
            bin.extend_from_slice(png);
            let image = push_json(
                doc,
                "images",
                serde_json::json!({"bufferView": view, "mimeType": "image/png"}),
            );
            let texture = push_json(doc, "textures", serde_json::json!({"source": image}));
            doc["materials"][m]["emissiveTexture"] = serde_json::json!({"index": texture});
            doc["materials"][m]["emissiveFactor"] = serde_json::json!([1.0, 1.0, 1.0]);
        }
    })
}

/// Bypass import validation to simulate an old or hand-edited pack.
fn insert_raw(db: &Path, logical: &str, bytes: &[u8]) {
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO sqlar (name, mode, mtime, sz, data) VALUES (?1, ?2, 0, ?3, ?4)",
        rusqlite::params![logical, pack::REGULAR_FILE_MODE, bytes.len() as i64, bytes],
    )
    .unwrap();
}

fn standard(name: &str, edit: impl FnOnce(&mut StandardMaterial)) -> MeshMaterial {
    let mut m = StandardMaterial {
        base_color_factor: [1.0; 4],
        base_color: None,
        metallic_factor: 1.0,
        roughness_factor: 1.0,
        metallic_roughness: None,
        normal: None,
        normal_scale: 1.0,
        occlusion: None,
        occlusion_strength: 1.0,
        emissive_factor: [0.0; 3],
        emissive: None,
        alpha_mask: false,
    };
    edit(&mut m);
    MeshMaterial {
        name: name.to_owned(),
        source: MaterialSource::Standard(Box::new(m)),
    }
}

#[test]
fn standard_gltf_materials_apply_spec_factors_and_never_borrow_a_same_named_set() {
    let tmp = TempDir::new("standard");
    let db = tmp.path().join("pack.sqlite");
    pack::import_staged(
        &db,
        &[
            StagedFile {
                logical_path: "textures/oak/basecolor.png".into(),
                bytes: encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([10, 200, 10]))),
            },
            StagedFile {
                logical_path: "textures/walnut/basecolor.png".into(),
                bytes: encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([200, 100, 50]))),
            },
        ],
    )
    .unwrap();
    let occlusion = encode_gray(&GrayImage::from_pixel(16, 16, image::Luma([0])));
    let emissive = encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([255, 255, 255])));
    let custom = vec![
        // Same name as the pack's `oak` set, but its own description must win untouched.
        standard("oak", |m| {
            m.base_color = Some(ImageSource::Uri(
                "../../textures/walnut/basecolor.png".into(),
            ));
            m.base_color_factor = [0.5, 0.5, 0.5, 1.0];
            m.occlusion = Some(ImageSource::Embedded(occlusion.as_slice().into()));
            m.occlusion_strength = 0.5;
            // glTF: an emissive texture without emissiveFactor emits nothing.
            m.emissive = Some(ImageSource::Embedded(emissive.as_slice().into()));
        }),
        MeshMaterial::named("oak"),
        standard("glow", |m| m.emissive_factor = [1.0, 0.5, 0.0]),
    ];
    let blocks = block_names();
    let (lib, stats) = compile_strict(&blocks, std::slice::from_ref(&db), &custom).unwrap();
    let base = blocks.len() * 6;
    let [walnut, oak, glow] = [0, 1, 2].map(|i| lib.faces[base + i].layer as usize);
    assert!(walnut != oak && walnut != 0 && oak != 0, "no merge by name");
    assert_eq!(stats.materials_decoded, 3);

    let lin = mipmap::srgb_to_linear;
    let enc = mipmap::linear_to_srgb;
    let expected = [
        enc(lin(200) * 0.5),
        enc(lin(100) * 0.5),
        enc(lin(50) * 0.5),
        255,
    ];
    assert_eq!(
        lib.colors[walnut][(3, 3)].0,
        expected,
        "factor multiplies in linear space once"
    );
    assert_eq!(
        lib.colors[oak][(3, 3)].0,
        [10, 200, 10, 255],
        "named set keeps its own pixels"
    );
    // occlusion R=0 at strength 0.5 -> 0.5; no normal map -> flat; no height.
    assert_eq!(lib.normals[walnut][(3, 3)].0, [128, 128, 128, 128]);
    // Undeclared metallic/roughness use glTF defaults 1.0: roughness 1 -> smoothness 0.
    assert_eq!(lib.surfaces[walnut][(3, 3)].0, [0, 10, 255, 0]);
    assert_eq!(lib.emissives[walnut][(3, 3)].0, [0, 0, 0, 255]);
    assert_eq!(lib.emissives[glow][(0, 0)].0, [255, enc(0.5), 0, 255]);
    assert_eq!(lib.colors[glow][(0, 0)].0, [255, 255, 255, 255]);

    let missing = vec![standard("ghost", |m| {
        m.base_color = Some(ImageSource::Uri(
            "../../textures/absent/basecolor.png".into(),
        ));
    })];
    let err = compile_strict(&blocks, std::slice::from_ref(&db), &missing).unwrap_err();
    assert!(err.contains("textures/absent/basecolor.png"), "{err}");
}

#[test]
fn model_overrides_follow_pack_order_and_isolate_packs_that_break_rules() {
    let tmp = TempDir::new("models");
    let base = tmp.path().join("base.sqlite");
    let broken = tmp.path().join("broken.sqlite");
    let dangling = tmp.path().join("dangling.sqlite");
    let walnut = encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([200, 100, 50])));
    let good_door = restyled_door("../../textures/walnut/basecolor.png", None);
    pack::import_staged(
        &base,
        &[
            StagedFile {
                logical_path: "textures/walnut/basecolor.png".into(),
                bytes: walnut.clone(),
            },
            StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: good_door.clone(),
            },
        ],
    )
    .unwrap();

    // A thinner collision slab changes gameplay; import refuses it, so plant it directly.
    let thin_door = restyle(&bundled("door"), |doc, _| {
        let c = doc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| n["name"] == "collision")
            .unwrap();
        doc["nodes"][c]["scale"] = serde_json::json!([1.0, 1.0, 2.0 / 3.0]);
    });
    assert!(
        pack::import_staged(
            &broken,
            &[StagedFile {
                logical_path: "models/blocks/door.glb".into(),
                bytes: thin_door.clone(),
            }]
        )
        .is_err()
    );
    pack::import_staged(
        &broken,
        &[StagedFile {
            logical_path: "textures/filler/basecolor.png".into(),
            bytes: walnut.clone(),
        }],
    )
    .unwrap();
    insert_raw(&broken, "models/blocks/door.glb", &thin_door);

    // Syntactically valid, but its texture exists in no pack of the combination.
    pack::import_staged(
        &dangling,
        &[StagedFile {
            logical_path: "models/blocks/door.glb".into(),
            bytes: restyled_door("../../textures/absent/basecolor.png", None),
        }],
    )
    .unwrap();

    let roots = vec![base.clone(), dangling.clone(), broken.clone()];
    let compiled = compile_packs(&roots, Selection::Runtime { explicit: None }).unwrap();
    assert_eq!(compiled.overrides, ["door"]);
    let lib = compiled.materials;
    let reasons: Vec<_> = lib
        .report()
        .packs
        .iter()
        .filter_map(|p| match &p.status {
            PackStatus::Skipped(reason) => Some((p.root.clone(), reason.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(
        reasons[0].0 == broken && reasons[0].1.contains("碰撞"),
        "{reasons:?}"
    );
    assert!(
        reasons[1].0 == dangling && reasons[1].1.contains("不存在"),
        "{reasons:?}"
    );

    // Strict checks and an explicitly selected bad pack fail instead of isolating.
    assert!(compile_packs(&roots, Selection::Strict).is_err());
    assert!(
        compile_packs(
            &roots,
            Selection::Runtime {
                explicit: Some(&broken)
            }
        )
        .is_err()
    );

    // The surviving combination compiles the restyled door material from the base pack.
    let expected = block::ModelCatalog::prepare(&[("door", &good_door)]).unwrap();
    let materials = expected.materials();
    let blocks = block_names();
    let slot = materials
        .iter()
        .position(|m| m.name == "timber" && m.standard().is_some())
        .unwrap();
    let layer = lib.faces[blocks.len() * 6 + slot].layer as usize;
    assert_eq!(lib.colors[layer][(0, 0)].0, [200, 100, 50, 255]);
    assert_eq!(
        lib.report()
            .packs
            .iter()
            .filter(|p| matches!(p.status, PackStatus::Skipped(_)))
            .count(),
        2
    );
}

#[test]
fn model_export_carries_uri_dependencies_verbatim_and_fails_without_partial_output() {
    let tmp = TempDir::new("export");
    let base = tmp.path().join("base.sqlite");
    let overlay = tmp.path().join("overlay.sqlite");
    let walnut = encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([200, 100, 50])));
    let glow = encode_rgb(&RgbImage::from_pixel(16, 16, Rgb([255, 120, 0])));
    let door = restyled_door("../../textures/walnut/basecolor.png", Some(&glow));
    pack::import_staged(
        &base,
        &[StagedFile {
            logical_path: "textures/walnut/basecolor.png".into(),
            bytes: walnut.clone(),
        }],
    )
    .unwrap();
    pack::import_staged(
        &overlay,
        &[StagedFile {
            logical_path: "models/blocks/door.glb".into(),
            bytes: door.clone(),
        }],
    )
    .unwrap();

    let out = tmp.path().join("out");
    let entries = pack::export_model_with_deps(
        &[base.clone(), overlay.clone()],
        "models/blocks/door.glb",
        &out,
    )
    .unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["models/blocks/door.glb", "textures/walnut/basecolor.png"]
    );
    assert_eq!(
        std::fs::read(out.join("models/blocks/door.glb")).unwrap(),
        door
    );
    assert_eq!(
        std::fs::read(out.join("textures/walnut/basecolor.png")).unwrap(),
        walnut
    );
    // The embedded PNG travels inside the original GLB, never as a separate file.
    let files = walk(&out);
    assert_eq!(files.len(), 2, "{files:?}");

    let lonely = tmp.path().join("lonely");
    let err = pack::export_model_with_deps(
        std::slice::from_ref(&overlay),
        "models/blocks/door.glb",
        &lonely,
    )
    .unwrap_err();
    assert!(err.contains("textures/walnut/basecolor.png"), "{err}");
    assert!(
        !lonely.exists(),
        "a missing dependency must not leave a half-written directory"
    );

    insert_raw(&base, "textures/walnut/basecolor.png", b"not a PNG");
    let err = pack::export_model_with_deps(&[base, overlay], "models/blocks/door.glb", &lonely)
        .unwrap_err();
    assert!(
        err.contains("base.sqlite") && err.contains("walnut/basecolor.png"),
        "{err}"
    );
    assert!(!lonely.exists());
}

mod startup;

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}
