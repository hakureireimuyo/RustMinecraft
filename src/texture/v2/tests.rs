use super::*;
use crate::assets::pack::{self, StagedFile};
use crate::texture::mipmap;
use image::{ExtendedColorType, GrayImage, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};
use std::sync::atomic::{AtomicUsize, Ordering};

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
    let custom = vec!["stained_panel".to_owned(), "timber".to_owned()];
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
    let custom = vec!["timber".to_owned()];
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
