use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn metadata() -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("lab crate lives two directories below the workspace root");
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .output()
        .expect("cargo metadata should start");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata returns JSON")
}

fn dependencies<'a>(metadata: &'a Value, package_name: &str) -> Vec<&'a Value> {
    metadata["packages"]
        .as_array()
        .expect("packages array")
        .iter()
        .find(|package| package["name"] == package_name)
        .unwrap_or_else(|| panic!("workspace package {package_name} is missing"))["dependencies"]
        .as_array()
        .expect("dependencies array")
        .iter()
        .collect()
}

fn names(dependencies: &[&Value]) -> BTreeSet<String> {
    dependencies
        .iter()
        .map(|dependency| {
            dependency["name"]
                .as_str()
                .expect("dependency name")
                .to_owned()
        })
        .collect()
}

#[test]
fn terrain_foundation_has_no_upward_or_platform_dependencies() {
    let metadata = metadata();
    assert!(dependencies(&metadata, "mc-terrain").is_empty());
}

#[test]
fn space_lab_only_depends_on_foundation_crates_and_the_game_cannot_see_it() {
    let metadata = metadata();
    let lab = dependencies(&metadata, "space-lab");
    let allowed: BTreeSet<String> = [
        "bytemuck",
        "env_logger",
        "glam",
        "image",
        "log",
        "mc-terrain",
        "pollster",
        "serde_json",
        "wgpu",
        "winit",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let actual = names(&lab);
    assert!(
        actual.is_subset(&allowed),
        "space-lab gained a non-foundation dependency: {:?}",
        actual.difference(&allowed).collect::<Vec<_>>()
    );
    assert!(!actual.contains("minecraft"));
    for dependency in lab {
        if let Some(path) = dependency["path"].as_str() {
            assert_eq!(
                dependency["name"], "mc-terrain",
                "unexpected path dependency {path}"
            );
        }
    }

    let game = dependencies(&metadata, "minecraft");
    assert!(!names(&game).contains("space-lab"));
    for dependency in game {
        if let Some(path) = dependency["path"].as_str() {
            assert_eq!(
                dependency["name"], "mc-terrain",
                "game acquired an upward path dependency: {path}"
            );
        }
    }
}
