use super::*;
use crate::binary::Writer;

fn string_field(out: &mut Writer, name: &str) {
    out.u8(name.len() as u8);
    out.bytes(name.as_bytes());
}

// A deliberately different complete library, independent of the ordering of the shipped file.
fn fixture(mesh_state: &str) -> Vec<u8> {
    let states: Vec<_> = StateId::all()
        .filter(|s| s.model_mode() != "procedural")
        .collect();
    let mut w = Writer::new(4096);
    w.bytes(b"MCMD");
    w.u16(1);
    w.u16(0);
    w.u16(states.len() as u16);
    for state in states {
        string_field(&mut w, state.key());
        let mesh = state.key() == mesh_state;
        w.bytes(&[1, 1, 1, 1, 1, if mesh { 0 } else { 255 }, u8::from(mesh)]);
        string_field(&mut w, "body");
        string_field(&mut w, INFO[state.block() as usize].name);
        w.bytes(&[0, 0, 0, 16, 16, 16]);
        w.u8(if mesh { 2 } else { 0 });
        if mesh {
            w.u16(1);
            string_field(&mut w, "iron");
            for n in [0., 0., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 0., 1.] {
                w.f32(n);
            }
        }
        w.bytes(&[0, 0, 0, 0, 16, 16, 16]);
        if mesh {
            string_field(&mut w, "body");
            for n in [0., 0.25, 0., 1., 0.25, 0.125, 1.25, 0.1, 8.] {
                w.f32(n);
            }
            w.u8(1);
        }
    }
    w.finish()
}

#[test]
fn full_enclosure_does_not_turn_uv_meshes_into_occluding_cubes() {
    let c = decode(&fixture("glowstone[lit=false]")).unwrap();
    let at = |key| &c.models[StateId::from_key(key).unwrap().slot()];
    let cube = at("stone");
    assert_eq!(cube.geometry, Geometry::Cube);
    assert!(std::ptr::eq(&cube.collision, cube.selection()));
    let model = at("glowstone[lit=false]");
    assert_eq!(model.cells, [1; 3]);
    assert_eq!(model.collision, Shape::FullCube);
    assert_eq!(model.selection(), &Shape::Empty);
    assert!(!model.covers_face(0, true, Bounds::FULL));
    assert_eq!(model.lights[0].position, [0.5, 0.75, 0.5]);
    assert!(!StateId::from_key("glowstone[lit=false]").unwrap().is_lit());
    assert!(matches!(
        at("glowstone[lit=true]").geometry,
        Geometry::Parts(_)
    ));
    assert_eq!(c.meshes.materials, ["iron"]);
    assert_eq!(c.meshes.triangles[0].corners[2], [0., 1., 0., 0., 1.]);
    assert!(validate_models(&fixture("glass")).is_err());
}

#[test]
fn rejects_every_truncation_and_extra_data() {
    let mut bytes = fixture("stone");
    validate_models(&bytes).unwrap();
    for end in 0..bytes.len() {
        assert!(validate_models(&bytes[..end]).is_err(), "{end}");
    }
    bytes.push(0);
    assert!(validate_models(&bytes).is_err());
    validate_models(BUILTIN).unwrap();
}

#[test]
fn rejects_invalid_header_state_ranges_owners_and_non_finite_values() {
    let original = fixture("stone");
    let first = 10 + 1 + "stone".len();
    let bounds = first + 7 + 5 + 6;
    let corner = bounds + 7 + 2 + 5;
    let light = corner + 60 + 7;
    for (index, value) in [
        (0, 0),
        (4, 2),
        (6, 1),
        (8, 0),
        (11, 0xff),
        (11, b'x'),
        (first, 2),
        (first + 3, 0),
        (first + 4, 65),
        (first + 6, 17),
        (bounds - 1, b'x'),
        (bounds, 16),
        (bounds + 5, 17),
        (bounds + 6, 4),
        (bounds + 7, 0),
        (light + 1, b'x'),
        (light + 41, 2),
    ] {
        let mut bytes = original.clone();
        bytes[index] = value;
        assert!(validate_models(&bytes).is_err(), "offset {index}");
    }
    for (index, value) in [
        (corner, f32::NAN),
        (corner + 20, 0.),
        (corner + 32, 0.),
        (corner + 4, 2.),
        (light + 5, f32::INFINITY),
        (light + 37, 17.),
    ] {
        let mut bytes = original.clone();
        bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
        assert!(validate_models(&bytes).is_err(), "offset {index}");
    }
    let mut bytes = original;
    let start = bytes.windows(6).position(|v| v == b"\x05grass").unwrap();
    bytes[start + 1..start + 6].copy_from_slice(b"stone");
    assert!(validate_models(&bytes).unwrap_err().contains("重复状态"));
}
