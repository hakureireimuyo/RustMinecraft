use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=MC_EMBED_ASSETS_DIR");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
    let dest = out_dir.join("embedded_assets.rs");

    let Some(raw_dir) = env::var_os("MC_EMBED_ASSETS_DIR").filter(|v| !v.is_empty()) else {
        fs::write(
            &dest,
            "pub const EMBEDDED_ASSETS_BUNDLED: bool = false;\n\
             pub const EMBEDDED_PACKS: &[(&str, &[u8])] = &[];\n\
             pub const EMBEDDED_SCENES: &[(&str, &[u8])] = &[];\n",
        )
        .expect("write empty embedded_assets.rs");
        return;
    };

    let raw_path = PathBuf::from(&raw_dir);
    let root = if raw_path.is_absolute() {
        raw_path
    } else {
        env::current_dir()
            .expect("resolve current_dir")
            .join(raw_path)
    };
    assert!(
        root.is_dir(),
        "MC_EMBED_ASSETS_DIR={} must point to an existing assets directory",
        root.display()
    );
    println!("cargo:rerun-if-changed={}", root.display());

    let packs = collect_files(&root.join("pbr"), "sqlite");
    let scenes = collect_files(&root.join("scenes"), "scene");

    let mut code = String::from("pub const EMBEDDED_ASSETS_BUNDLED: bool = true;\n");
    code.push_str("pub const EMBEDDED_PACKS: &[(&str, &[u8])] = &[\n");
    for path in &packs {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .expect("UTF-8 pack filename");
        let full = path.to_str().expect("UTF-8 pack path");
        writeln!(code, "    ({name:?}, include_bytes!({full:?})),").unwrap();
    }
    code.push_str("];\n");

    code.push_str("pub const EMBEDDED_SCENES: &[(&str, &[u8])] = &[\n");
    for path in &scenes {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("UTF-8 scene stem");
        assert!(
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "invalid embedded scene stem: {stem}"
        );
        let full = path.to_str().expect("UTF-8 scene path");
        writeln!(code, "    ({stem:?}, include_bytes!({full:?})),").unwrap();
    }
    code.push_str("];\n");

    fs::write(&dest, code).expect("write embedded_assets.rs");
}

fn collect_files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    if !dir.is_dir() {
        return Vec::new();
    }
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let path = entry.expect("dir entry").path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some(ext) {
            println!("cargo:rerun-if-changed={}", path.display());
            files.push(path);
        }
    }
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files
}
