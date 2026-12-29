"""Build a portable game ZIP with explicitly selected v2 SQLite resource packs."""
import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import NamedTemporaryFile, TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]


def open_pack(db_path: Path):
    resolved = db_path.resolve()
    if not resolved.is_file() or resolved.suffix.lower() != ".sqlite":
        raise ValueError(f"{resolved}: expected a .sqlite resource pack")
    return sqlite3.connect(f"{resolved.as_uri()}?mode=ro", uri=True)


def snapshot_pack(source: Path, snapshot: Path):
    # Backup includes committed WAL pages even while the authoring tool is open.
    with closing(open_pack(source)) as db, closing(sqlite3.connect(snapshot)) as dest:
        db.backup(dest)
        if dest.execute("PRAGMA journal_mode=DELETE").fetchone() != ("delete",):
            raise ValueError(f"{source}: snapshot still requires a journal")
    return snapshot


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
    sources = [path.resolve() for path in packs]
    if not 1 <= len(sources) <= 10000:
        raise ValueError("expected 1-10000 packs in overlay order")
    if len(set(sources)) != len(sources):
        raise ValueError("duplicate resource pack; specify each source only once")
    if output.resolve() in sources:
        raise ValueError("output ZIP must not replace a source pack")
    with TemporaryDirectory(prefix="minecraft-packs-") as directory:
        entries = []
        for i, source in enumerate(sources):
            snapshot = snapshot_pack(source, Path(directory) / f"{i:04d}.sqlite")
            print(f"{snapshot.name} <- {source}", flush=True)
            entries.append((snapshot, Path("assets/pbr") / snapshot.name))
        exe = build_game()
        # Validate exactly what we ship, not the live sources or auto-discovered local packs.
        snapshots = [source for source, _ in entries]
        subprocess.run([exe, "pack", "check", "--combine", *snapshots], cwd=ROOT, check=True)
        entries.append((exe, Path(exe.name)))
        write_archive(entries, output)


def write_archive(entries, output):
    entries.extend((p, p.relative_to(ROOT)) for p in sorted((ROOT / "assets/scenes").glob("*.scene")))
    license_path = Path("assets/fonts/DejaVuSansMono-LICENSE.txt")
    entries.append((ROOT / license_path, license_path))
    if any(output.resolve() == source.resolve() for source, _ in entries):
        raise ValueError("output ZIP must not replace a packaged file")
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
                        help="v2 SQLite game pack; repeat to overlay packs in the order given")
    parser.add_argument("--output", type=Path, default=ROOT / "dist/minecraft.zip")
    args = parser.parse_args()
    try:
        package(args.pack, args.output)
    except (OSError, ValueError, sqlite3.Error, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Packaging failed: {error}\n")
