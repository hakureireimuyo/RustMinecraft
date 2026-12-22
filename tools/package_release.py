"""Build a portable game ZIP with explicitly selected, unpacked MC PBR packs."""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import NamedTemporaryFile
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]


def pack_files(root):
    """Use manifest paths, not a recursive copy of an artist's working directory."""
    root = root.resolve()
    blocks = json.loads((root / "blocks.json").read_text(encoding="utf-8"))
    manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    if blocks["format_version"] != 2 or manifest["format_version"] != 2:
        raise ValueError(f"{root}: expected MC PBR v2 file layout")
    materials = {item["name"] for item in manifest["texture_sets"]}
    exports = {item["file"] for item in manifest["exports"]}
    for block in blocks["blocks"]:
        key = block.get("id", block.get("name"))
        if not isinstance(key, str) or not key:
            raise ValueError(f"{root}: block has no string ID")
        for face, group in block["face_exports"].items():
            if group is not None and (group not in exports or block["faces"].get(face) not in materials):
                raise ValueError(f"{root}: unresolved material for {key}.{face}")

    paths = {Path("blocks.json"), Path("manifest.json")}
    for item in manifest["exports"]:
        for filename in item["files"].values():
            relative = Path(filename)
            source = (root / relative).resolve()
            if (relative.anchor or ".." in relative.parts or not source.is_relative_to(root)
                    or relative.suffix.lower() != ".png" or not source.is_file()):
                raise ValueError(f"{root}: invalid or missing PNG: {filename}")
            paths.add(relative)
    return sorted(paths)


def build_game():
    run = subprocess.run(
        ["cargo", "build", "--locked", "--release", "--bin", "minecraft",
         "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8", check=True,
    )
    for line in run.stdout.splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "minecraft":
            return Path(item["executable"])
    raise RuntimeError("Cargo did not report the game executable")


def package(packs, output):
    entries = [(source / path, Path("assets/pbr") / f"{i:04d}" / path)
               for i, source in enumerate(packs) for path in pack_files(source)]
    exe = build_game()
    entries.append((exe, Path(exe.name)))
    entries.extend((p, p.relative_to(ROOT)) for p in sorted((ROOT / "assets/scenes").glob("*.scene")))
    entries.extend((p, p.relative_to(ROOT)) for p in sorted((ROOT / "assets/parts").glob("*.part")))
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, delete=False) as tmp:
        tmp_path = Path(tmp.name)
    try:
        with ZipFile(tmp_path, "w", ZIP_DEFLATED) as archive:
            for source, destination in entries:
                archive.write(source, destination.as_posix())
        os.replace(tmp_path, output)
    finally:
        tmp_path.unlink(missing_ok=True)
    print(output.resolve())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pack", type=Path, required=True, action="append",
                        help="PBR directory; repeat to overlay packs in the order given")
    parser.add_argument("--output", type=Path, default=ROOT / "dist/minecraft.zip")
    args = parser.parse_args()
    try:
        package(args.pack, args.output)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Packaging failed: {error}\n")
