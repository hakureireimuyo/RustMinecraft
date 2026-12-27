use super::*;
use crate::binary::Writer;

fn text(out: &mut Writer, name: &str) {
    out.u8(name.len() as u8);
    out.bytes(name.as_bytes());
}

// An independent complete library. Mesh nodes, root lights and shape bindings use fixed test data.
fn fixture(custom: BlockId) -> Vec<u8> {
    let blocks: Vec<_> = (0..INFO.len() as u16)
        .filter(|&id| StateId::default_for(id).unwrap().model_mode() != "procedural")
        .collect();
    let mut w = Writer::new(4096);
    w.bytes(b"MCMD");
    w.u16(2);
    w.u16(0);
    w.u16(blocks.len() as u16);
    for id in blocks {
        text(&mut w, INFO[id as usize].name);
        let mesh = id == custom || matches!(id, TORCH | STONE_SLAB | FURNACE | DOOR | BENCH);
        let name = if id == DOOR { "panel" } else { "body" };
        w.bytes(&[
            1 + u8::from(id == BENCH),
            1 + u8::from(id == DOOR),
            1,
            mesh as u8,
            1,
            if mesh { 0 } else { 255 },
            mesh as u8,
        ]);
        if mesh {
            w.bytes(&[0; 16]);
            text(&mut w, name);
            for _ in 0..3 {
                w.f32(0.5);
            }
            w.u16(1);
            text(&mut w, "iron");
            for n in [0., 0., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 0., 1.] {
                w.f32(n);
            }
        }
        w.bytes(&[0, 0, 0, 0, 16, 16, 16]);
        if mesh {
            text(&mut w, "flame");
            text(&mut w, name);
            let offset = if id == DOOR {
                [0.25, 1., 0.]
            } else {
                [0., 0.25, 0.]
            };
            for n in offset.into_iter().chain([1., 0.25, 0.125, 1.25, 0.1, 8.]) {
                w.f32(n);
            }
            w.u8(1);
        }
    }
    w.finish()
}

#[test]
fn a_detailed_stone_keeps_its_support_policy_without_gaining_cube_face_culling() {
    let state = StateId::from_command("stone").unwrap();
    let cube = decode(&fixture(GLOWSTONE)).unwrap();
    let mesh = decode(&fixture(STONE)).unwrap();
    assert!(cube.models[state.slot()].covers_face(0, true, Bounds::FULL));
    assert!(!mesh.models[state.slot()].covers_face(0, true, Bounds::FULL));
    assert!(state.definition().supports_attachment);
    assert!(state.definition().blocks_sight);
    assert!(!StateId::stone_slab(false).definition().supports_attachment);
    assert!(
        StateId::from_command("glass")
            .unwrap()
            .definition()
            .supports_attachment
    );
}

#[test]
fn full_enclosure_does_not_turn_uv_meshes_into_occluding_cubes() {
    let c = decode(&fixture(GLOWSTONE)).unwrap();
    let at = |key| &c.models[StateId::from_key(key).unwrap().slot()];
    let cube = at("stone");
    assert_eq!(cube.geometry, Geometry::Cube);
    assert!(std::ptr::eq(&cube.collision, cube.selection()));
    let model = at("glowstone[lit=false]");
    assert_eq!(model.collision, Shape::FullCube);
    assert_eq!(model.selection(), &Shape::Empty);
    assert!(!model.covers_face(0, true, Bounds::FULL));
    assert_eq!(model.lights[0].position, [0.5, 0.75, 0.5]);
    assert!(model.active_lights().is_empty());
    assert_eq!(at("glowstone[lit=true]").geometry, model.geometry);
    assert_eq!(c.meshes.materials, ["iron"]);
    assert_eq!(c.meshes.triangles[0].corners[2], [0., 1., 0., 0., 1.]);
    assert!(validate_models(&fixture(GLASS)).is_err());
}

#[test]
fn rejects_every_truncation_and_extra_data() {
    let mut bytes = fixture(STONE);
    validate_models(&bytes).unwrap();
    for end in 0..bytes.len() {
        assert!(validate_models(&bytes[..end]).is_err(), "{end}");
    }
    bytes.push(0);
    assert!(validate_models(&bytes).is_err());
    validate_models(BUILTIN).unwrap();
}

#[test]
fn rejects_invalid_header_ids_ranges_owners_and_non_finite_values() {
    let original = fixture(STONE);
    let first = 10 + 1 + "stone".len();
    let node = first + 7 + 16;
    let corner = node + 5 + 14 + 5;
    let bounds = corner + 60 + 1;
    let light = bounds + 6;
    for (index, value) in [
        (0, 0),
        (4, 1),
        (6, 1),
        (8, 0),
        (11, 0xff),
        (11, b'x'),
        (first, 2),
        (first + 3, 65),
        (first + 4, 65),
        (first + 6, 17),
        (node + 1, b'!'),
        (node + 17, 0),
        (bounds, 16),
        (bounds + 5, 17),
        (light + 1, b'!'),
        (light + 7, b'x'),
        (light + 47, 2),
    ] {
        let mut bytes = original.clone();
        bytes[index] = value;
        assert!(validate_models(&bytes).is_err(), "offset {index}");
    }
    for (index, value) in [
        (first + 7, 2.),
        (first + 19, f32::NAN),
        (node + 5, f32::INFINITY),
        (corner, f32::NAN),
        (corner + 20, 0.),
        (corner + 32, 0.),
        (corner + 4, 2.),
        (light + 11, f32::INFINITY),
        (light + 43, 17.),
    ] {
        let mut bytes = original.clone();
        bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
        assert!(validate_models(&bytes).is_err(), "offset {index}");
    }
    let mut bytes = original;
    let start = bytes.windows(6).position(|v| v == b"\x05grass").unwrap();
    bytes[start + 1..start + 6].copy_from_slice(b"stone");
    assert!(validate_models(&bytes).unwrap_err().contains("重复方块"));
}

#[test]
fn multi_cell_poses_share_geometry_and_reject_a_hinge_outside_the_footprint() {
    let closed = StateId::from_command("door").unwrap();
    let bench = StateId::from_command("bench").unwrap();
    let lit = decode(&fixture(STONE)).unwrap();
    let lamp = |state: StateId| lit.models[state.slot()].lights[0].position;
    assert_eq!(lamp(closed), [0.75, 1.5, 0.5]);
    assert_eq!(lamp(closed.toggled().unwrap()), [0.5, 1.5, 0.75]);
    assert_eq!(
        lamp(closed.with_facing(Facing::East).unwrap().toggled().unwrap()),
        [0.25, 1.5, 0.5]
    );
    for side in Facing::ALL {
        let door = closed.with_facing(side).unwrap();
        let open = door.toggled().unwrap();
        assert_eq!(open.toggled(), Some(door));
        assert_eq!(open.members(), door.members());
        assert_eq!(door.members()[0].0, [0, 1, 0]);
        assert_ne!(door.collision(), open.collision());
        let model = open.resolve().model;
        assert_eq!(model.cells, [1, 2, 1]);
        assert_eq!(model.selection(), &model.collision);
        let (Geometry::Mesh(nodes), Geometry::Mesh(rest)) =
            (&model.geometry, &closed.resolve().model.geometry)
        else {
            panic!()
        };
        assert!(std::sync::Arc::ptr_eq(nodes, rest));
        assert_eq!(
            model.placement.point(nodes[0].pivot),
            door.resolve().model.placement.point(nodes[0].pivot)
        );
        let wide = bench.with_facing(side).unwrap();
        let along_x = matches!(side, Facing::North | Facing::South);
        assert_eq!(
            wide.members()[0].0,
            if along_x { [1, 0, 0] } else { [0, 0, 1] }
        );
        assert_eq!(wide.collision().boxes().len(), 4);
        for &(_, member) in wide.members().iter().chain(door.members()) {
            assert_eq!(StateId::from_command(member.key()), None);
            assert_eq!(member.resolve().model.geometry, Geometry::Invisible);
            assert!(member.resolve().model.lights.is_empty());
        }
    }
    let mut bytes = fixture(STONE);
    let panel = bytes.windows(6).position(|w| w == b"\x05panel").unwrap();
    bytes[panel + 6..panel + 10].copy_from_slice(&0.75f32.to_le_bytes());
    assert!(validate_models(&bytes).unwrap_err().contains("超出占格"));
    bytes[panel + 1] = b'x';
    assert!(validate_models(&bytes).is_err());
}
