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

fn workspace_names(dependencies: &[&Value]) -> BTreeSet<String> {
    dependencies
        .iter()
        .filter(|dependency| dependency["path"].is_string())
        .map(|dependency| {
            dependency["name"]
                .as_str()
                .expect("dependency name")
                .to_owned()
        })
        .collect()
}

#[test]
fn foundation_crates_have_no_upward_or_platform_dependencies() {
    let metadata = metadata();
    assert!(workspace_names(&dependencies(&metadata, "mc-nature")).is_empty());
    assert!(workspace_names(&dependencies(&metadata, "mc-content")).is_empty());
    assert_eq!(
        workspace_names(&dependencies(&metadata, "mc-simulation")),
        BTreeSet::from(["mc-content".to_owned()])
    );
    assert_eq!(
        workspace_names(&dependencies(&metadata, "mc-terrain")),
        BTreeSet::from(["mc-content".to_owned(), "mc-nature".to_owned()])
    );

    let platform_crates: BTreeSet<String> = [
        "cpal",
        "env_logger",
        "glyphon",
        "image",
        "kira",
        "pollster",
        "rerun",
        "rusqlite",
        "sysinfo",
        "wgpu",
        "winit",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for package in ["mc-nature", "mc-content", "mc-simulation", "mc-terrain"] {
        let actual = names(&dependencies(&metadata, package));
        let leaked: Vec<_> = actual.intersection(&platform_crates).collect();
        assert!(
            leaked.is_empty(),
            "foundation crate `{package}` acquired platform/host dependencies: {leaked:?}"
        );
    }
}

#[test]
fn space_lab_has_no_repository_dependencies_and_the_game_cannot_see_it() {
    let metadata = metadata();
    let lab = dependencies(&metadata, "space-lab");
    let allowed: BTreeSet<String> = [
        "bytemuck",
        "env_logger",
        "glam",
        "image",
        "log",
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
            panic!(
                "space-lab must stay independent of repository crates; found `{}` at {path}",
                dependency["name"]
            );
        }
    }

    let game = dependencies(&metadata, "minecraft");
    assert!(!names(&game).contains("space-lab"));
    for dependency in game {
        if let Some(path) = dependency["path"].as_str() {
            let name = dependency["name"].as_str().expect("dependency name");
            assert!(
                matches!(
                    name,
                    "mc-content" | "mc-nature" | "mc-simulation" | "mc-terrain"
                ),
                "game acquired an upward path dependency: {name} at {path}"
            );
        }
    }
}

#[test]
fn factory_programs_are_independent_and_share_only_a_view_library() {
    let metadata = metadata();
    let root = Path::new(metadata["workspace_root"].as_str().unwrap());
    let factory = root.join("factory");
    assert!(!factory.join("Cargo.toml").exists());
    assert!(factory.join("mc-view/Cargo.toml").is_file());

    for package in metadata["packages"].as_array().unwrap() {
        let manifest = Path::new(package["manifest_path"].as_str().unwrap());
        if !manifest.starts_with(&factory) {
            continue;
        }
        let name = package["name"].as_str().unwrap();
        assert_eq!(manifest, factory.join(name).join("Cargo.toml"));
        let targets = package["targets"].as_array().unwrap();
        let local_deps = workspace_names(&dependencies(&metadata, name));
        if name == "mc-view" {
            assert!(
                local_deps.is_empty(),
                "the view must not import research code"
            );
            assert!(targets.iter().any(|target| target["kind"][0] == "lib"));
            assert!(!targets.iter().any(|target| target["kind"][0] == "bin"));
            continue;
        }
        assert!(
            targets
                .iter()
                .any(|target| target["kind"][0] == "bin" && target["name"] == name),
            "{name} must be runnable on its own"
        );
        for dep in local_deps {
            assert!(
                matches!(
                    dep.as_str(),
                    "mc-content" | "mc-nature" | "mc-simulation" | "mc-terrain" | "mc-view"
                ),
                "{name} acquired an upward or cross-program dependency: {dep}"
            );
        }
    }

    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        let direct = names(&dependencies(&metadata, name));
        for backend in ["parry3d", "rapier3d"] {
            assert_eq!(
                direct.contains(backend),
                name == "collision",
                "only the collision workstation should depend on {backend}; check {name}"
            );
        }
    }
}
