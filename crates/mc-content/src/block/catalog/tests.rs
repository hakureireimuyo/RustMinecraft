use super::*;
use serde_json::{Value, json};

/// Minimal standard glTF 2.0 binary writer for fixtures. Coordinates are model space with the
/// minimum corner of the root cell at the origin, exactly as an exporter would place them.
#[derive(Default)]
struct Glb {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<String>,
    nodes: Vec<Value>,
    roots: Vec<usize>,
    lights: Vec<Value>,
}

impl Glb {
    fn floats(&mut self, data: &[f32], ty: &str, width: usize) -> usize {
        let offset = self.bin.len();
        for v in data {
            self.bin.extend_from_slice(&v.to_le_bytes());
        }
        self.views
            .push(json!({"buffer": 0, "byteOffset": offset, "byteLength": data.len() * 4}));
        let mut accessor = json!({
            "bufferView": self.views.len() - 1,
            "componentType": 5126,
            "count": data.len() / width,
            "type": ty,
        });
        if ty == "VEC3" {
            let axis = |i: usize, f: fn(f32, f32) -> f32| {
                data.iter().skip(i).step_by(3).copied().reduce(f).unwrap()
            };
            accessor["min"] = json!([axis(0, f32::min), axis(1, f32::min), axis(2, f32::min)]);
            accessor["max"] = json!([axis(0, f32::max), axis(1, f32::max), axis(2, f32::max)]);
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    /// Triangles as three `[x, y, z, u, v]` corners in the node's local space.
    fn mesh(&mut self, material: Option<&str>, triangles: &[[[f32; 5]; 3]]) -> usize {
        let corners = triangles.iter().flatten();
        let positions: Vec<f32> = corners.clone().flat_map(|c| [c[0], c[1], c[2]]).collect();
        let uvs: Vec<f32> = corners.flat_map(|c| [c[3], c[4]]).collect();
        let mut primitive = json!({"attributes": {
            "POSITION": self.floats(&positions, "VEC3", 3),
            "TEXCOORD_0": self.floats(&uvs, "VEC2", 2),
        }});
        if let Some(name) = material {
            let index = match self.materials.iter().position(|m| m == name) {
                Some(i) => i,
                None => {
                    self.materials.push(name.into());
                    self.materials.len() - 1
                }
            };
            primitive["material"] = json!(index);
        }
        self.meshes.push(json!({"primitives": [primitive]}));
        self.meshes.len() - 1
    }

    fn cuboid(&mut self, lo: [f32; 3], hi: [f32; 3]) -> usize {
        let p = |x: usize, y: usize, z: usize| {
            [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z], x as f32, y as f32]
        };
        self.mesh(None, &[[p(0, 0, 0), p(1, 0, 0), p(0, 1, 1)], [p(1, 1, 1), p(0, 1, 0), p(1, 0, 1)]])
    }

    fn node(&mut self, node: Value, root: bool) -> usize {
        self.nodes.push(node);
        if root {
            self.roots.push(self.nodes.len() - 1);
        }
        self.nodes.len() - 1
    }

    fn light(&mut self, color: [f32; 3], intensity: f32, range: f32) -> usize {
        self.lights.push(json!({"type": "point", "color": color, "intensity": intensity,
            "range": range, "extras": {"source_radius": 0.125, "casts_shadows": true}}));
        self.lights.len() - 1
    }

    fn finish(&self) -> Vec<u8> {
        let mut doc = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": self.roots}],
            "nodes": self.nodes,
        });
        if !self.meshes.is_empty() {
            doc["meshes"] = json!(self.meshes);
            doc["accessors"] = json!(self.accessors);
            doc["bufferViews"] = json!(self.views);
            doc["buffers"] = json!([{"byteLength": self.bin.len()}]);
        }
        if !self.materials.is_empty() {
            doc["materials"] = Value::Array(self.materials.iter().map(|n| json!({"name": n})).collect());
        }
        if !self.lights.is_empty() {
            doc["extensionsUsed"] = json!(["KHR_lights_punctual"]);
            doc["extensions"] = json!({"KHR_lights_punctual": {"lights": self.lights}});
        }
        let mut text = serde_json::to_vec(&doc).unwrap();
        while text.len() % 4 != 0 {
            text.push(b' ');
        }
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + text.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(text.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&text);
        if !bin.is_empty() {
            out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            out.extend_from_slice(b"BIN\0");
            out.extend_from_slice(&bin);
        }
        out
    }
}

const TRI: [[f32; 5]; 3] = [[0., 0., 0., 0., 0.], [1., 0., 0., 1., 0.], [0., 1., 0., 0., 1.]];

/// One UV triangle named `body` with a full-cube collision box.
fn detailed(material: Option<&str>, triangle: [[f32; 5]; 3]) -> Glb {
    let mut g = Glb::default();
    let mesh = g.mesh(material, &[triangle]);
    g.node(json!({"name": "body", "mesh": mesh}), true);
    let full = g.cuboid([0.; 3], [1.; 3]);
    g.node(json!({"name": "collision", "mesh": full}), true);
    g
}

#[test]
fn bundled_models_are_valid_and_plain_cubes_need_no_model() {
    validate_models(&[]).unwrap();
    let c = build(&[]).unwrap();
    let at = |key| &c.models[StateId::from_key(key).unwrap().slot()];
    for key in ["stone", "glass", "glowstone[lit=true]"] {
        assert_eq!(at(key).geometry, Geometry::Cube, "{key}");
        assert_eq!(at(key).collision, Shape::FullCube);
        assert!(std::ptr::eq(&at(key).collision, at(key).selection()));
    }
    assert_eq!(at("glowstone[lit=true]").lights[0].position, Vec3::splat(0.5));
    assert!(at("glowstone[lit=false]").active_lights().is_empty());
    assert!(at("stone").lights.is_empty());
    let mut names = c.meshes.materials.clone();
    names.sort();
    assert_eq!(names, ["brick", "embers", "iron", "soot", "stone_slab", "timber", "torch"]);
}

#[test]
fn a_detailed_stone_keeps_its_support_policy_without_gaining_cube_face_culling() {
    let state = StateId::from_command("stone").unwrap();
    let glb = detailed(Some("iron"), TRI).finish();
    let mesh = build(&[("stone", &glb)]).unwrap();
    let model = &mesh.models[state.slot()];
    let Geometry::Mesh(nodes) = &model.geometry else {
        panic!("stone should use its glTF mesh")
    };
    assert!(!model.covers_face(0, true, Bounds::FULL));
    assert_eq!(model.collision, Shape::FullCube);
    assert!(mesh.meshes.materials.iter().any(|m| m == "iron"));
    let corners = mesh.meshes.triangles[nodes[0].triangles.start as usize].corners;
    assert_eq!(corners[2], [0., 1., 0., 0., 1.]);
    assert!(build(&[]).unwrap().models[state.slot()].covers_face(0, true, Bounds::FULL));
    assert!(state.definition().supports_attachment);
    assert!(!StateId::stone_slab(false).definition().supports_attachment);
}

#[test]
fn registry_rules_decide_which_blocks_need_or_forbid_a_mesh() {
    let glb = detailed(Some("iron"), TRI).finish();
    assert!(validate_glb_for_block("glass", &glb).unwrap_err().contains("默认立方体"));
    let mut lamp_only = Glb::default();
    let light = lamp_only.light([1.; 3], 1., 8.);
    lamp_only.node(
        json!({"name": "flame", "translation": [0.5, 0.5, 0.5],
            "extensions": {"KHR_lights_punctual": {"light": light}}}),
        true,
    );
    let lamp_only = lamp_only.finish();
    validate_glb_for_block("glowstone", &lamp_only).unwrap();
    assert!(validate_glb_for_block("torch", &lamp_only).unwrap_err().contains("网格"));
    assert!(validate_glb_for_block("water", &glb).is_err());
    assert!(validate_glb_for_block("unknown", &glb).is_err());
    assert!(
        validate_models(&[("stone", &glb), ("stone", &glb)])
            .unwrap_err()
            .contains("重复方块")
    );
}

#[test]
fn rejects_every_truncation_and_foreign_bytes() {
    let glb = detailed(Some("iron"), TRI).finish();
    validate_glb_for_block("stone", &glb).unwrap();
    for end in 0..glb.len() {
        assert!(validate_glb_for_block("stone", &glb[..end]).is_err(), "{end}");
    }
    assert!(validate_glb_for_block("stone", b"MCMD\x02\x00").is_err());
}

#[test]
fn rejects_geometry_names_boxes_and_lights_outside_the_rules() {
    let bad_triangles = [
        [[0., 0., 0., 0., 0.], [1.5, 0., 0., 1., 0.], [0., 1., 0., 0., 1.]],
        [[0., 0., 0., 0., 0.], [1., 0., 0., 0., 0.], [0., 1., 0., 0., 0.]],
        [[0., 0., 0., 0., 0.], [1., 0., 0., 1., 0.], [2., 0., 0., 0., 1.]],
        [[0., 0., 0., 0., 0.], [1., 0., 0., f32::NAN, 0.], [0., 1., 0., 0., 1.]],
    ];
    for triangle in bad_triangles {
        let glb = detailed(Some("iron"), triangle).finish();
        assert!(validate_glb_for_block("stone", &glb).is_err(), "{triangle:?}");
    }
    assert!(
        validate_glb_for_block("stone", &detailed(None, TRI).finish())
            .unwrap_err()
            .contains("材质名")
    );
    let mut renamed = detailed(Some("iron"), TRI);
    renamed.nodes[0]["name"] = json!("my body");
    assert!(validate_glb_for_block("stone", &renamed.finish()).is_err());
    let mut twice = detailed(Some("iron"), TRI);
    twice.node(json!({"name": "body", "mesh": 0}), true);
    assert!(validate_glb_for_block("stone", &twice.finish()).unwrap_err().contains("重复"));
    let mut loose = detailed(Some("iron"), TRI);
    let off_grid = loose.cuboid([0.; 3], [0.5, 0.51, 0.5]);
    loose.node(json!({"name": "selection", "mesh": off_grid}), true);
    assert!(validate_glb_for_block("stone", &loose.finish()).unwrap_err().contains("1/16"));
    for (translation, range) in [([0.5, 0.5, 0.5], 17.), ([0.5, 1.5, 0.5], 8.)] {
        let mut lit = detailed(Some("iron"), TRI);
        let light = lit.light([1.; 3], 1., range);
        lit.node(
            json!({"name": "flame", "translation": translation,
                "extensions": {"KHR_lights_punctual": {"light": light}}}),
            true,
        );
        assert!(validate_glb_for_block("stone", &lit.finish()).is_err(), "{translation:?}");
    }
}

/// Door fixture: the panel origin is the hinge, its child light follows the swing.
fn door(hinge: [f32; 3]) -> Vec<u8> {
    let mut g = Glb::default();
    let local = TRI.map(|[x, y, z, u, v]| [x - hinge[0], y - hinge[1], z - hinge[2], u, v]);
    let mesh = g.mesh(Some("iron"), &[local]);
    let light = g.light([1., 0.25, 0.125], 1.25, 8.);
    let lamp = g.node(
        json!({"name": "flame",
            "translation": [0.75 - hinge[0], 1.5 - hinge[1], 0.5 - hinge[2]],
            "extensions": {"KHR_lights_punctual": {"light": light}}}),
        false,
    );
    g.node(json!({"name": "panel", "mesh": mesh, "translation": hinge, "children": [lamp]}), true);
    let slab = g.cuboid([0.; 3], [1., 2., 0.1875]);
    g.node(json!({"name": "collision", "mesh": slab}), true);
    g.finish()
}

#[test]
fn multi_cell_poses_share_geometry_and_reject_a_hinge_outside_the_footprint() {
    let closed = StateId::from_command("door").unwrap();
    let bench = StateId::from_command("bench").unwrap();
    let fixture = door([0.5; 3]);
    let lit = build(&[("door", &fixture)]).unwrap();
    let lamp = |state: StateId| lit.models[state.slot()].lights[0].position;
    assert_eq!(lit.models[closed.slot()].lights[0].node, Some(0));
    assert_eq!(lamp(closed), Vec3::new(0.75, 1.5, 0.5));
    assert_eq!(lamp(closed.toggled().unwrap()), Vec3::new(0.5, 1.5, 0.75));
    assert_eq!(
        lamp(closed.with_facing(Facing::East).unwrap().toggled().unwrap()),
        Vec3::new(0.25, 1.5, 0.5)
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
    let swung = validate_glb_for_block("door", &door([0.75, 0.5, 0.5])).unwrap_err();
    assert!(swung.contains("超出占格"), "{swung}");
}
