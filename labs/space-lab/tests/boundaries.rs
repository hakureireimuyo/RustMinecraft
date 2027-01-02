use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

const GAME_CORES: &[&str] = &[
    "activity-core",
    "content",
    "grid",
    "interaction-core",
    "lighting-core",
    "lod-core",
    "mellow-core",
    "mesh",
    "movement-core",
    "nature-core",
    "simulation",
    "terrain",
    "vegetation-core",
    "visibility-core",
    "voxel",
];

// This core is exercised by the factory first. Joining the game is a separate boundary.
const FACTORY_CORES: &[&str] = &["voxel-spaces-core"];

fn is_core(name: &str) -> bool {
    GAME_CORES.contains(&name) || FACTORY_CORES.contains(&name)
}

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
    assert!(dependencies(&metadata, "grid").is_empty());
    assert!(workspace_names(&dependencies(&metadata, "nature-core")).is_empty());
    assert!(workspace_names(&dependencies(&metadata, "content")).is_empty());
    assert_eq!(
        workspace_names(&dependencies(&metadata, "simulation")),
        BTreeSet::from(["content".to_owned()])
    );
    assert_eq!(
        workspace_names(&dependencies(&metadata, "terrain")),
        BTreeSet::from(["content", "grid", "nature-core"].map(str::to_owned))
    );
    assert_eq!(
        names(&dependencies(&metadata, "activity-core")),
        BTreeSet::from(["grid".to_owned()])
    );
    assert_eq!(
        workspace_names(&dependencies(&metadata, "lighting-core")),
        BTreeSet::from(["grid", "nature-core"].map(str::to_owned))
    );
    assert_eq!(
        names(&dependencies(&metadata, "voxel")),
        BTreeSet::from(["content".to_owned()])
    );
    assert_eq!(
        names(&dependencies(&metadata, "mesh")),
        BTreeSet::from(["bytemuck", "content", "grid", "terrain", "voxel"].map(str::to_owned))
    );

    for (name, expected) in [
        ("interaction-core", &["glam", "content", "simulation"][..]),
        ("lod-core", &["glam", "grid"]),
        ("mellow-core", &["bytemuck", "glam"]),
        (
            "movement-core",
            &["glam", "content", "simulation", "visibility-core"],
        ),
        ("vegetation-core", &["grid", "content", "terrain"]),
        ("visibility-core", &["glam"]),
        (
            "voxel-spaces-core",
            &[
                "content",
                "glam",
                "grid",
                "interaction-core",
                "simulation",
                "voxel",
            ],
        ),
    ] {
        assert_eq!(
            names(&dependencies(&metadata, name)),
            expected.iter().map(|&dep| dep.to_owned()).collect(),
            "{name} should use only its declared inputs"
        );
    }

    let platform_crates: BTreeSet<String> = [
        "cpal",
        "env_logger",
        "glyphon",
        "image",
        "kira",
        "log",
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
    for &package in GAME_CORES.iter().chain(FACTORY_CORES) {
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
                GAME_CORES.contains(&name),
                "game acquired an upward path dependency: {name} at {path}"
            );
        }
    }
}

#[test]
fn hosts_and_components_use_the_same_workspace_sources() {
    let metadata = metadata();
    let crates = Path::new(metadata["workspace_root"].as_str().unwrap()).join("crates");
    // Check every edge, including transitive consumers and test-only inputs.
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        for dep in dependencies(&metadata, name) {
            let core = dep["name"].as_str().unwrap();
            if is_core(core) {
                assert_eq!(
                    dep["path"].as_str(),
                    crates.join(core).to_str(),
                    "{name} -> {core}"
                );
            }
        }
    }

    // A missing edge is also a regression, even when the remaining paths are all valid.
    for (consumer, expected) in [
        ("minecraft", GAME_CORES),
        ("activity", &["activity-core", "simulation"]),
        ("collision", &["content", "grid", "voxel"]),
        (
            "interaction",
            &["content", "interaction-core", "simulation"],
        ),
        (
            "lighting",
            &[
                "lighting-core",
                "lod-core",
                "mellow-core",
                "mesh",
                "visibility-core",
                "voxel",
            ],
        ),
        ("lod", &["grid", "lod-core"]),
        ("meshing", &["content", "grid", "mesh", "terrain", "voxel"]),
        (
            "movement",
            &["content", "movement-core", "simulation", "visibility-core"],
        ),
        ("nature", &["nature-core", "terrain"]),
        (
            "vegetation",
            &["content", "grid", "terrain", "vegetation-core"],
        ),
        ("visibility", &["visibility-core"]),
        (
            "voxel-spaces",
            &["content", "simulation", "voxel-spaces-core"],
        ),
    ] {
        let deps = workspace_names(&dependencies(&metadata, consumer));
        for &core in expected {
            assert!(deps.contains(core), "{consumer} must import {core}");
        }
    }
}

#[test]
fn collision_fixtures_do_not_pull_in_world_generation() {
    let metadata = metadata();
    let mut pending = vec!["collision".to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if seen.insert(name.clone()) {
            assert!(
                !matches!(name.as_str(), "terrain" | "nature-core"),
                "collision should use fixed voxel fixtures, not {name}"
            );
            pending.extend(workspace_names(&dependencies(&metadata, &name)));
        }
    }
}

#[test]
fn factory_programs_are_independent_and_share_only_a_view_library() {
    let metadata = metadata();
    let root = Path::new(metadata["workspace_root"].as_str().unwrap());
    let factory = root.join("factory");
    assert!(!factory.join("Cargo.toml").exists());
    assert!(factory.join("view/Cargo.toml").is_file());

    for package in metadata["packages"].as_array().unwrap() {
        let manifest = Path::new(package["manifest_path"].as_str().unwrap());
        if !manifest.starts_with(&factory) {
            continue;
        }
        let name = package["name"].as_str().unwrap();
        assert_eq!(manifest, factory.join(name).join("Cargo.toml"));
        let targets = package["targets"].as_array().unwrap();
        let local_deps = workspace_names(&dependencies(&metadata, name));
        if name == "view" {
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
                dep == "view" || is_core(&dep),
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
