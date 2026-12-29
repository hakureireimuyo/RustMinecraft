use crate::{texture::MaterialLibrary, world::block};

#[test]
fn clean_checkout_needs_no_material_pack() {
    let library = MaterialLibrary::builtins();
    let base = block::INFO.len() * 6;
    let slots = &block::mesh_library().materials;
    assert_eq!(library.faces.len(), base + slots.len());
    let torch = library.faces[base + slots.iter().position(|s| s.name == "torch").unwrap()].layer;
    for (_, y, pixel) in library.emissives[torch as usize].enumerate_pixels() {
        let rgb = if y < 4 { [255, 188, 75] } else { [0, 0, 0] };
        assert_eq!(pixel.0[..3], rgb);
    }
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
    assert_eq!((report.layers, report.tile_size), (7 + slots.len(), 16));
    assert!(report.packs.is_empty());
}
