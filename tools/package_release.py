"""Build a portable game ZIP with explicitly selected SQLite material packs."""
import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import NamedTemporaryFile, TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile
import zlib

ROOT = Path(__file__).resolve().parents[1]
CHANNEL_COMPONENTS = {
    "color": 3,
    "opacity": 1,
    "normal_xy": 2,
    "ao": 1,
    "height": 1,
    "roughness": 1,
    "metallic": 1,
    "f0": 1,
    "emissive": 1,
}


def open_pack(db_path: Path):
    resolved = db_path.resolve()
    if not resolved.is_file() or resolved.suffix.lower() != ".sqlite":
        raise ValueError(f"{resolved}: expected a .sqlite material database file")
    return sqlite3.connect(f"{resolved.as_uri()}?mode=ro", uri=True)


def snapshot_pack(source: Path, snapshot: Path):
    # Backup includes committed WAL pages even while the authoring tool is open.
    with closing(open_pack(source)) as db, closing(sqlite3.connect(snapshot)) as dest:
        db.backup(dest)
        dest.execute("PRAGMA journal_mode=DELETE").fetchone()
    try:
        validate_sqlite_pack(snapshot)
    except (ValueError, sqlite3.Error, zlib.error) as error:
        raise ValueError(f"{source}: invalid material snapshot: {error}") from error
    return snapshot


def validate_sqlite_pack(db_path: Path) -> Path:
    """Validate SQLite schema, referenced materials, and raw channel blobs before packaging."""
    resolved = db_path.resolve()
    conn = open_pack(resolved)
    try:
        row = conn.execute(
            "SELECT value FROM meta WHERE key = 'format_version'"
        ).fetchone()
        if not row or row[0] != "1":
            raise ValueError(f"{resolved}: expected SQLite material format_version = 1")

        materials = {}
        for name, resolution in conn.execute("SELECT name, resolution FROM materials"):
            if resolution not in (16, 32, 64, 128):
                raise ValueError(f"{resolved}: invalid resolution {resolution} for {name}")
            materials[name] = resolution

        for mat_name, res in materials.items():
            channels = conn.execute(
                "SELECT channel, state, const_value, data_blob FROM material_channels WHERE material = ?",
                (mat_name,),
            ).fetchall()
            seen = set()
            for ch_name, state, const_val, blob in channels:
                if ch_name not in CHANNEL_COMPONENTS:
                    raise ValueError(f"{resolved}: unknown channel {mat_name}.{ch_name}")
                seen.add(ch_name)
                k = CHANNEL_COMPONENTS[ch_name]
                if len(const_val or b"") != k:
                    raise ValueError(f"{resolved}: invalid const_value length on {mat_name}.{ch_name}")
                if state == "texture":
                    if blob is None:
                        raise ValueError(f"{resolved}: missing data_blob on {mat_name}.{ch_name}")
                    raw = zlib.decompress(blob)
                    if len(raw) != res * res * k:
                        raise ValueError(f"{resolved}: size mismatch on {mat_name}.{ch_name}")
            missing = set(CHANNEL_COMPONENTS) - seen
            if missing:
                raise ValueError(f"{resolved}: material {mat_name} missing channels {sorted(missing)}")

        for block_id, mode, all_mat in conn.execute(
            "SELECT block_id, mode, all_material FROM block_roster"
        ):
            if mode == "all":
                mat = (all_mat or "").strip()
                if mat and mat not in materials:
                    raise ValueError(f"{resolved}: unresolved material `{mat}` for {block_id}")
            elif mode == "faces":
                for (mat,) in conn.execute(
                    "SELECT material FROM block_faces WHERE block_id = ?", (block_id,)
                ):
                    mat = (mat or "").strip()
                    if mat and mat not in materials:
                        raise ValueError(f"{resolved}: unresolved material `{mat}` for {block_id}")
            else:
                raise ValueError(f"{resolved}: invalid mode `{mode}` on {block_id}")
    finally:
        conn.close()
    return resolved


def build_game() -> Path:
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
    with TemporaryDirectory(prefix="minecraft-packs-") as directory:
        models = Path("assets/models/blocks.mcmodel")
        snapshot_model = Path(directory) / models.name
        snapshot_model.write_bytes((ROOT / models).read_bytes())
        entries = [(snapshot_model, models)]
        for i, source in enumerate(packs):
            snapshot = snapshot_pack(source, Path(directory) / f"{i:04d}.sqlite")
            entries.append((snapshot, Path("assets/pbr") / snapshot.name))
        exe = build_game()
        subprocess.run([exe, "models", snapshot_model], cwd=ROOT, check=True)
        entries.append((exe, Path(exe.name)))
        write_archive(entries, output)


def write_archive(entries, output):
    entries.extend((p, p.relative_to(ROOT)) for p in sorted((ROOT / "assets/scenes").glob("*.scene")))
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
                        help="SQLite material DB path; repeat to overlay packs in the order given")
    parser.add_argument("--output", type=Path, default=ROOT / "dist/minecraft.zip")
    args = parser.parse_args()
    try:
        package(args.pack, args.output)
    except (OSError, ValueError, sqlite3.Error, zlib.error, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Packaging failed: {error}\n")
