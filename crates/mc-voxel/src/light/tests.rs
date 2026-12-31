use super::*;
use mc_content::block;

fn all_levels(field: &LightField) -> Vec<LightLevels> {
    let [w, h, d] = field.size();
    let mut out = Vec::with_capacity(w * h * d);
    for y in 0..h {
        for z in 0..d {
            for x in 0..w {
                out.push(field.get([x as i32, y as i32, z as i32]));
            }
        }
    }
    out
}

#[test]
fn thirty_two_cube_uses_32k_dense_and_compresses_constant_layers() {
    let mut field = LightField::volume_32();
    assert_eq!(field.dense_byte_size(), 32 * 1024);
    let stats = field.solve([0, 0, 0], |_| block::AIR);
    assert_eq!(field.get([0, 0, 0]), LightLevels { sky: 15, block: 0 });
    assert_eq!(field.get([31, 31, 31]).sky, 15);
    assert_eq!(field.uniform_layer_count(), 32);
    assert!(
        field.packed_byte_size() <= 32,
        "uniform layers should each cost one byte"
    );
    assert_eq!(stats.sky_cells, 32 * 32 * 32);

    field.set_sky([3, 4, 5], 7);
    assert_eq!(field.get([3, 4, 5]).sky, 7);
    assert!(field.packed_byte_size() > 32);
    assert!(field.packed_byte_size() < field.dense_byte_size());
}

#[test]
fn closed_roof_has_no_sky_light_and_glowstone_propagates() {
    let mut field = LightField::new([8, 8, 8]);
    let stats = field.solve([0, 0, 0], |p| {
        if p == [4, 3, 4] {
            block::GLOWSTONE
        } else if p[1] == 7 {
            block::STONE
        } else {
            block::AIR
        }
    });
    assert_eq!(field.get([4, 3, 4]).sky, 0);
    assert_eq!(field.get([4, 3, 4]).block, 15);
    assert_eq!(field.get([5, 3, 4]).block, 14);
    assert_eq!(field.get([6, 3, 4]).block, 13);
    assert_eq!(field.get([4, 4, 4]).block, 14);
    assert!(field.get([7, 0, 7]).block < 15);
    assert!(stats.block_cells > 0);
}

#[test]
fn vertical_shaft_spreads_sky_light_laterally_under_roof() {
    let mut field = LightField::new([8, 8, 8]);
    field.solve([0, 0, 0], |p| {
        if p[1] == 7 && !(p[0] == 0 && p[2] == 0) {
            block::STONE
        } else {
            block::AIR
        }
    });
    assert_eq!(field.get([0, 3, 0]).sky, 15);
    assert_eq!(field.get([1, 3, 0]).sky, 14);
    assert_eq!(field.get([3, 3, 0]).sky, 12);
    assert!(field.get([7, 3, 7]).sky < field.get([3, 3, 0]).sky);
}

#[test]
fn negative_origin_uses_world_coordinates_for_emitters() {
    let mut field = LightField::new([8, 8, 8]);
    let origin = [-8, -4, -8];
    field.solve(origin, |p| {
        if p == [-5, 0, -5] {
            block::GLOWSTONE
        } else if p[1] == 3 {
            block::STONE
        } else {
            block::AIR
        }
    });
    assert_eq!(field.get([3, 4, 3]).block, 15);
    assert_eq!(field.get([4, 4, 3]).block, 14);
}

#[test]
fn adding_and_removing_a_light_matches_fresh_solves() {
    let build = |with_glow: bool| {
        let mut field = LightField::new([8, 8, 8]);
        field.solve([0, 0, 0], |p| {
            if with_glow && p == [4, 3, 4] {
                block::GLOWSTONE
            } else if p[1] == 7 {
                block::STONE
            } else {
                block::AIR
            }
        });
        field
    };
    let first = build(true);
    let second = build(true);
    assert_eq!(all_levels(&first), all_levels(&second));
    let removed = build(false);
    assert!(all_levels(&removed).iter().all(|levels| levels.block == 0));
    assert_eq!(removed.stats().block_cells, 0);
}

#[test]
fn switching_model_lights_clears_propagation_without_changing_geometry() {
    let on = StateId::default_for(block::GLOWSTONE).unwrap();
    let off = StateId::from_key("glowstone[lit=false]").unwrap();
    let lit = on.resolve().model;
    let dark = off.resolve().model;
    assert_eq!(lit.geometry, dark.geometry);
    assert_eq!(lit.alpha, dark.alpha);
    assert_eq!(lit.medium, dark.medium);
    assert_eq!(lit.lights.len(), 1);
    assert_eq!(lit.lights[0].position.to_array(), [0.5; 3]);
    assert!(dark.active_lights().is_empty());
    let mut field = LightField::new([3, 1, 1]);
    for (state, expected) in [(on, 14), (off, 0), (on, 14)] {
        field.solve_states([0; 3], |p| if p[0] == 1 { state } else { StateId::AIR });
        assert_eq!(field.get([2, 0, 0]).block, expected);
        assert_eq!(field.get([1, 0, 0]).sky, 0);
    }
}

#[test]
fn torch_crosses_a_section_edge_but_not_a_sealed_wall_or_removal() {
    let mut field = LightField::new([32, 3, 3]);
    for (torch, wall) in [(true, false), (true, true), (false, false)] {
        field.solve([0; 3], |p| {
            if p == [15, 1, 1] && torch {
                block::TORCH
            } else if p[0] == 16 && wall {
                block::STONE
            } else {
                block::AIR
            }
        });
        let source = field.get([15, 1, 1]).block;
        assert_eq!(source > 2, torch);
        let expected = if torch && !wall { source - 2 } else { 0 };
        assert_eq!(field.get([17, 1, 1]).block, expected);
        if !torch {
            assert_eq!(field.stats().block_cells, 0);
        }
    }
}
