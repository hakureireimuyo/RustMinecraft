"""Build portable archives, standalone single-file binaries, asset/source bundles, and publish GitHub Releases."""
import argparse
from contextlib import closing
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tarfile
from tempfile import NamedTemporaryFile, TemporaryDirectory
import time
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
RELEASES_DIR = ROOT / "dist/releases"
APP_LICENSE = Path("LICENSE")
FONT_LICENSE = Path("assets/fonts/DejaVuSansMono-LICENSE.txt")
WORKFLOW_FILE = "release.yml"

PACK_PRIORITY = {
    "base.sqlite": 0,
    "local.sqlite": 1,
    "materials.sqlite": 2,
}

TARGET_PLATFORMS = {
    "x86_64-pc-windows-msvc": "windows-x86_64",
    "aarch64-pc-windows-msvc": "windows-arm64",
    "x86_64-unknown-linux-gnu": "linux-x86_64",
    "aarch64-unknown-linux-gnu": "linux-arm64",
    "aarch64-apple-darwin": "macos-arm64",
    "x86_64-apple-darwin": "macos-x86_64",
}

TAG_PATTERN = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
_MSVC_ENV_CACHE = None


@dataclass(frozen=True)
class ReleaseArtifacts:
    tag: str
    platform: str
    standalone_binary: Path
    portable_archive: Path
    dmg_installer: Path | None = None
    assets_archive: Path | None = None
    source_with_assets_archive: Path | None = None

    def all_files(self) -> list[Path]:
        ordered = [
            self.assets_archive,
            self.source_with_assets_archive,
            self.standalone_binary,
            self.portable_archive,
            self.dmg_installer,
        ]
        return [path for path in ordered if path is not None]


def cargo_version(manifest: Path = ROOT / "Cargo.toml") -> str:
    text = manifest.read_text(encoding="utf-8")
    in_package = False
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if in_package:
            match = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if match:
                return match.group(1)
    raise RuntimeError(f"无法从 {manifest} 解析 [package].version")


def validate_tag(tag: str) -> str:
    cleaned = tag.strip()
    if not TAG_PATTERN.match(cleaned) or ".." in cleaned:
        raise ValueError(f"非法版本标签 `{tag}`（仅允许字母、数字、点、下划线和连字符）")
    return cleaned


def host_target_triple() -> str:
    machine = platform.machine().lower()
    if machine in ("amd64", "x86_64", "x64"):
        arch = "x86_64"
    elif machine in ("arm64", "aarch64"):
        arch = "aarch64"
    else:
        raise RuntimeError(f"不支持的主机架构: {machine}")

    if sys.platform == "win32":
        return f"{arch}-pc-windows-msvc"
    if sys.platform == "darwin":
        return f"{arch}-apple-darwin"
    if sys.platform.startswith("linux"):
        return f"{arch}-unknown-linux-gnu"
    raise RuntimeError(f"不支持的主机操作系统: {sys.platform}")


def platform_label(target: str | None = None) -> str:
    triple = target or host_target_triple()
    if triple in TARGET_PLATFORMS:
        return TARGET_PLATFORMS[triple]
    raise ValueError(f"不支持的目标三元组 `{triple}`（支持: {', '.join(TARGET_PLATFORMS)}）")


def discover_local_packs(assets_root: Path = ROOT / "assets") -> list[Path]:
    """Match `src/texture/source.rs::discover_packs` priority order."""
    pbr_dir = assets_root / "pbr"
    if not pbr_dir.is_dir():
        return []
    packs = [
        entry.resolve()
        for entry in pbr_dir.iterdir()
        if entry.is_file() and entry.suffix == ".sqlite"
    ]
    packs.sort(key=lambda p: (PACK_PRIORITY.get(p.name, 3), p.name))
    return packs


def resolve_pack_sources(
    explicit_packs: list[Path] | None,
    *,
    no_packs: bool = False,
    assets_root: Path = ROOT / "assets",
) -> list[Path]:
    if no_packs:
        if explicit_packs:
            raise ValueError("--no-packs 不能与 --pack 同时使用")
        return []
    if explicit_packs:
        return [path.resolve() for path in explicit_packs]
    discovered = discover_local_packs(assets_root)
    if not discovered:
        raise ValueError(
            f"在 {assets_root / 'pbr'} 下未找到 .sqlite 资源包；"
            "请放入 v2 资源包、显式传 --pack <路径>，或传 --no-packs 仅打包内置资源"
        )
    return discovered


def open_pack(db_path: Path):
    resolved = db_path.resolve()
    if not resolved.is_file() or resolved.suffix.lower() != ".sqlite":
        raise ValueError(f"{resolved}: expected a .sqlite resource pack")
    return sqlite3.connect(f"{resolved.as_uri()}?mode=ro", uri=True)


def snapshot_pack(source: Path, snapshot: Path):
    # Backup includes committed WAL pages even while the authoring tool is open.
    snapshot.parent.mkdir(parents=True, exist_ok=True)
    with closing(open_pack(source)) as db, closing(sqlite3.connect(snapshot)) as dest:
        db.backup(dest)
        if dest.execute("PRAGMA journal_mode=DELETE").fetchone() != ("delete",):
            raise ValueError(f"{source}: snapshot still requires a journal")
    return snapshot


def _windows_msvc_env() -> dict[str, str]:
    global _MSVC_ENV_CACHE
    if _MSVC_ENV_CACHE is not None:
        return dict(_MSVC_ENV_CACHE)
    env = dict(os.environ)
    if os.name != "nt" or "VCINSTALLDIR" in env or "VSCMD_VER" in env:
        _MSVC_ENV_CACHE = env
        return dict(env)

    candidates = []
    prog_x86 = os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")
    vswhere = Path(prog_x86) / "Microsoft Visual Studio/Installer/vswhere.exe"
    if vswhere.is_file():
        probe = subprocess.run(
            [
                str(vswhere),
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            encoding="utf-8",
            check=False,
        )
        for line in probe.stdout.splitlines():
            if line.strip():
                candidates.append(Path(line.strip()) / "VC/Auxiliary/Build/vcvars64.bat")

    for base in (os.environ.get("ProgramFiles", r"C:\Program Files"), prog_x86):
        vs_root = Path(base) / "Microsoft Visual Studio"
        if vs_root.is_dir():
            candidates.extend(sorted(vs_root.glob("*/*/VC/Auxiliary/Build/vcvars64.bat"), reverse=True))

    for vcvars in candidates:
        if not vcvars.is_file():
            continue
        dump = subprocess.run(
            f'cmd.exe /d /s /c ""{vcvars}" >nul && set"',
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
        if dump.returncode == 0 and dump.stdout:
            parsed = {}
            for line in dump.stdout.splitlines():
                if "=" in line and not line.startswith("="):
                    key, value = line.split("=", 1)
                    parsed[key] = value
            if "VCINSTALLDIR" in parsed:
                _MSVC_ENV_CACHE = parsed
                return dict(parsed)

    _MSVC_ENV_CACHE = env
    return dict(env)


def build_game(*, target: str | None = None, embed_assets_dir: Path | None = None) -> Path:
    cmd = [
        "cargo",
        "build",
        "--locked",
        "--profile",
        "dist",
        "--features",
        "dist",
        "--bin",
        "minecraft",
        "--message-format=json-render-diagnostics",
    ]
    if target:
        cmd.extend(["--target", target])
    env = _windows_msvc_env()
    if embed_assets_dir is None:
        env.pop("MC_EMBED_ASSETS_DIR", None)
    else:
        env["MC_EMBED_ASSETS_DIR"] = str(embed_assets_dir.resolve())

    run = subprocess.run(cmd, cwd=ROOT, env=env, stdout=subprocess.PIPE, encoding="utf-8", check=True)
    for line in run.stdout.splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "minecraft":
            return Path(item["executable"])
    raise RuntimeError("Cargo did not report the game executable")


def _atomic_write_zip(entries: list[tuple[Path, Path]], output: Path) -> Path:
    resolved_output = output.resolve()
    if any(resolved_output == source.resolve() for source, _ in entries):
        raise ValueError("output ZIP must not replace a packaged file")
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, delete=False) as tmp:
        tmp_path = Path(tmp.name)
    try:
        with ZipFile(tmp_path, "w", ZIP_DEFLATED) as archive:
            seen = set()
            for source, destination in entries:
                arcname = destination.as_posix()
                if arcname in seen:
                    raise ValueError(f"duplicate archive entry: {arcname}")
                seen.add(arcname)
                archive.write(source, arcname)
        os.replace(tmp_path, output)
    finally:
        tmp_path.unlink(missing_ok=True)
    return resolved_output


def _atomic_write_tar_gz(entries: list[tuple[Path, Path]], output: Path, *, executable_names: set[str]) -> Path:
    resolved_output = output.resolve()
    if any(resolved_output == source.resolve() for source, _ in entries):
        raise ValueError("output archive must not replace a packaged file")
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, delete=False) as tmp:
        tmp_path = Path(tmp.name)
    try:
        with tarfile.open(tmp_path, "w:gz") as archive:
            for source, destination in entries:
                arcname = destination.as_posix()
                info = archive.gettarinfo(str(source), arcname=arcname)
                info.uid = 0
                info.gid = 0
                info.uname = "root"
                info.gname = "root"
                info.mode = 0o755 if arcname in executable_names else 0o644
                with source.open("rb") as handle:
                    archive.addfile(info, handle)
        os.replace(tmp_path, output)
    finally:
        tmp_path.unlink(missing_ok=True)
    return resolved_output


def _atomic_copy_file(source: Path, output: Path, *, executable: bool = False) -> Path:
    if output.resolve() == source.resolve():
        raise ValueError("output file must not replace source binary")
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, delete=False) as tmp:
        tmp_path = Path(tmp.name)
    try:
        shutil.copy2(source, tmp_path)
        if executable and os.name != "nt":
            tmp_path.chmod(0o755)
        os.replace(tmp_path, output)
    finally:
        tmp_path.unlink(missing_ok=True)
    return output.resolve()


def write_archive(entries, output):
    full_entries = list(entries)
    full_entries.extend((p, p.relative_to(ROOT)) for p in sorted((ROOT / "assets/scenes").glob("*.scene")))
    full_entries.append((ROOT / FONT_LICENSE, FONT_LICENSE))
    if (ROOT / APP_LICENSE).is_file():
        full_entries.append((ROOT / APP_LICENSE, APP_LICENSE))
    resolved = _atomic_write_zip(full_entries, output)
    print(resolved)


def _validate_pack_list(packs: list[Path], *, allow_empty: bool = False) -> list[Path]:
    sources = [path.resolve() for path in packs]
    if not allow_empty and not (1 <= len(sources) <= 10000):
        raise ValueError("expected 1-10000 packs in overlay order")
    if len(sources) > 10000:
        raise ValueError("expected at most 10000 packs in overlay order")
    if len(set(sources)) != len(sources):
        raise ValueError("duplicate resource pack; specify each source only once")
    return sources


def package(packs, output, *, allow_empty: bool = False):
    """Build a single portable game ZIP (kept compatible with existing unit tests and single-file invocations)."""
    sources = _validate_pack_list(packs, allow_empty=allow_empty)
    if output.resolve() in sources:
        raise ValueError("output ZIP must not replace a source pack")
    for source in sources:
        with closing(open_pack(source)):
            pass
    with TemporaryDirectory(prefix="minecraft-packs-") as directory:
        entries = []
        for i, source in enumerate(sources):
            snapshot = snapshot_pack(source, Path(directory) / f"{i:04d}.sqlite")
            print(f"{snapshot.name} <- {source}", flush=True)
            entries.append((snapshot, Path("assets/pbr") / snapshot.name))
        exe = build_game()
        # Validate exactly what we ship, not the live sources or auto-discovered local packs.
        snapshots = [source for source, _ in entries]
        if snapshots:
            subprocess.run([exe, "pack", "check", "--combine", *snapshots], cwd=ROOT, check=True)
        else:
            subprocess.run([exe, "models"], cwd=ROOT, check=True)
        entries.append((exe, Path(exe.name)))
        write_archive(entries, output)


def stage_local_assets(sources: list[Path], staging_assets: Path) -> list[Path]:
    """Snapshot SQLite packs and copy fixed scenes + font license into `staging_assets/`."""
    snapshots = []
    pbr_dir = staging_assets / "pbr"
    pbr_dir.mkdir(parents=True, exist_ok=True)
    for i, source in enumerate(sources):
        snapshot = snapshot_pack(source, pbr_dir / f"{i:04d}.sqlite")
        print(f"{snapshot.name} <- {source}", flush=True)
        snapshots.append(snapshot)

    scenes_dir = staging_assets / "scenes"
    scenes_dir.mkdir(parents=True, exist_ok=True)
    for scene in sorted((ROOT / "assets/scenes").glob("*.scene")):
        shutil.copy2(scene, scenes_dir / scene.name)

    fonts_dir = staging_assets / "fonts"
    fonts_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / FONT_LICENSE, fonts_dir / FONT_LICENSE.name)
    return snapshots


def stage_from_assets_zip(assets_zip: Path, staging_assets: Path) -> list[Path]:
    """Extract and strictly verify a pre-packaged `*-assets.zip` downloaded in CI."""
    resolved = assets_zip.resolve()
    if not resolved.is_file():
        raise ValueError(f"{resolved}: 找不到资产压缩包")
    with ZipFile(resolved, "r") as archive:
        for info in archive.infolist():
            if info.is_dir():
                continue
            posix = PurePosixPath(info.filename)
            if posix.is_absolute() or ".." in posix.parts or not posix.parts or posix.parts[0] != "assets":
                raise ValueError(f"{resolved}: 非法资产归档路径 `{info.filename}`")
            rel = Path(*posix.parts[1:])
            dest = staging_assets / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(info, "r") as src, dest.open("wb") as dst:
                shutil.copyfileobj(src, dst)

    snapshots = sorted((staging_assets / "pbr").glob("*.sqlite")) if (staging_assets / "pbr").is_dir() else []
    for snap in snapshots:
        with closing(open_pack(snap)) as db:
            mode = db.execute("PRAGMA journal_mode").fetchone()
            if mode not in (("delete",), ("memory",), ("off",)):
                raise ValueError(f"{snap}: 快照 journal_mode={mode} 非法")
    if not (staging_assets / "fonts" / FONT_LICENSE.name).is_file():
        fonts_dir = staging_assets / "fonts"
        fonts_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / FONT_LICENSE, fonts_dir / FONT_LICENSE.name)
    return snapshots


def _staged_asset_entries(staging_assets: Path) -> list[tuple[Path, Path]]:
    entries = []
    for path in sorted(staging_assets.rglob("*")):
        if path.is_file():
            entries.append((path, Path("assets") / path.relative_to(staging_assets)))
    return entries


def write_source_with_assets_archive(snapshots: list[Path], output: Path, *, git_ref: str = "HEAD") -> Path:
    """Create a clean `git archive` source ZIP augmented with the validated `assets/pbr/*.sqlite` snapshots."""
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, suffix=".zip", delete=False) as tmp:
        tmp_path = Path(tmp.name)
    try:
        subprocess.run(
            ["git", "archive", "--format=zip", "--output", str(tmp_path), git_ref],
            cwd=ROOT,
            check=True,
        )
        with ZipFile(tmp_path, "a", ZIP_DEFLATED) as archive:
            existing = set(archive.namelist())
            for snap in snapshots:
                arcname = (Path("assets/pbr") / snap.name).as_posix()
                if arcname in existing:
                    raise ValueError(f"source archive already contains {arcname}")
                archive.write(snap, arcname)
        os.replace(tmp_path, output)
    finally:
        tmp_path.unlink(missing_ok=True)
    return output.resolve()


def build_macos_dmg(standalone_exe: Path, tag: str, output_dmg: Path) -> Path | None:
    """Package `Minecraft.app` + `/Applications` drag-install shortcut into a compressed `.dmg` on macOS."""
    if sys.platform != "darwin" or not shutil.which("hdiutil"):
        return None
    version = tag[1:] if tag.startswith("v") and len(tag) > 1 and tag[1].isdigit() else tag
    plist = f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDisplayName</key>
    <string>RustMinecraft</string>
    <key>CFBundleExecutable</key>
    <string>minecraft</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.hakureireimuyo.rustminecraft</string>
    <key>CFBundleName</key>
    <string>RustMinecraft</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
"""
    output_dmg.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="minecraft-dmg-") as dmg_stage, NamedTemporaryFile(
        dir=output_dmg.parent, suffix=".dmg", delete=False
    ) as tmp:
        tmp_dmg = Path(tmp.name)
    try:
        with TemporaryDirectory(prefix="minecraft-dmg-src-") as src_dir:
            root = Path(src_dir)
            app_contents = root / "RustMinecraft.app/Contents"
            macos_dir = app_contents / "MacOS"
            macos_dir.mkdir(parents=True, exist_ok=True)
            (app_contents / "Info.plist").write_text(plist, encoding="utf-8")
            app_bin = macos_dir / "minecraft"
            shutil.copy2(standalone_exe, app_bin)
            app_bin.chmod(0o755)
            os.symlink("/Applications", root / "Applications")
            subprocess.run(
                [
                    "hdiutil",
                    "create",
                    "-volname",
                    f"RustMinecraft {tag}",
                    "-srcfolder",
                    str(root),
                    "-ov",
                    "-format",
                    "UDZO",
                    str(tmp_dmg),
                ],
                check=True,
            )
        os.replace(tmp_dmg, output_dmg)
    finally:
        tmp_dmg.unlink(missing_ok=True)
    return output_dmg.resolve()


def _can_execute_target_on_host(target: str | None) -> bool:
    if target is None:
        return True
    host = host_target_triple()
    if target == host:
        return True
    # Different OS cannot execute directly.
    if target.split("-", 2)[-1] != host.split("-", 2)[-1]:
        return False
    return False


def _verify_slim_binary(exe: Path, snapshots: list[Path], *, target: str | None):
    if not _can_execute_target_on_host(target):
        print(f"跳过跨架构二进制运行校验 ({target})", flush=True)
        return
    cmd = [exe, "pack", "check", "--combine", *snapshots] if snapshots else [exe, "models"]
    res = subprocess.run(
        cmd,
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
        check=True,
    )
    if res.stdout and res.stdout.strip():
        print(res.stdout.strip(), flush=True)


def _verify_embedded_binary(exe: Path, *, target: str | None):
    if not _can_execute_target_on_host(target):
        return
    with TemporaryDirectory(prefix="minecraft-verify-standalone-") as isolated_cwd:
        res = subprocess.run(
            [exe, "pack", "check", "--embedded"],
            cwd=isolated_cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            encoding="utf-8",
            errors="replace",
            check=True,
        )
        if res.stdout and res.stdout.strip():
            print(res.stdout.strip(), flush=True)
        subprocess.run(
            [exe, "maps"],
            cwd=isolated_cwd,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=True,
        )


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def prune_old_local_releases(*, keep_dir: Path | None = None, releases_root: Path | None = None):
    """Remove previous local version directories under `dist/releases/` without touching unrelated files in `dist/`."""
    target_root = RELEASES_DIR if releases_root is None else releases_root
    if not target_root.is_dir():
        return
    resolved_keep = keep_dir.resolve() if keep_dir is not None else None
    for child in list(target_root.iterdir()):
        if resolved_keep is not None and child.resolve() == resolved_keep:
            continue
        if child.is_dir():
            shutil.rmtree(child)
        else:
            child.unlink(missing_ok=True)
    if resolved_keep is None and not any(target_root.iterdir()):
        target_root.rmdir()


def cleanup_published_artifacts(
    artifacts: ReleaseArtifacts,
    out_dir: Path,
    *,
    releases_root: Path | None = None,
):
    """Delete local packaged files after a successful GitHub Release upload and prune any older local release dirs."""
    target_root = RELEASES_DIR if releases_root is None else releases_root
    for item in artifacts.all_files():
        item.unlink(missing_ok=True)
    resolved_out = out_dir.resolve()
    resolved_releases_root = target_root.resolve()
    if resolved_out.is_dir() and (
        resolved_out.parent == resolved_releases_root or not any(resolved_out.iterdir())
    ):
        shutil.rmtree(resolved_out, ignore_errors=True)
    prune_old_local_releases(keep_dir=None, releases_root=target_root)
    print(f"已自动清理本地打包产物目录: {resolved_out}", flush=True)


def build_release_bundle(
    *,
    tag: str,
    out_dir: Path,
    packs: list[Path] | None = None,
    no_packs: bool = False,
    from_assets_zip: Path | None = None,
    target: str | None = None,
    platform_only: bool = False,
    git_ref: str = "HEAD",
) -> ReleaseArtifacts:
    clean_tag = validate_tag(tag)
    plat = platform_label(target)
    out_dir = out_dir.resolve()
    if out_dir.parent == RELEASES_DIR.resolve():
        prune_old_local_releases(keep_dir=out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    sources = []
    if from_assets_zip is None:
        raw_sources = resolve_pack_sources(packs, no_packs=no_packs)
        sources = _validate_pack_list(raw_sources, allow_empty=no_packs)
        for src in sources:
            with closing(open_pack(src)):
                pass

    with TemporaryDirectory(prefix="minecraft-release-stage-") as temp_root:
        staging_assets = Path(temp_root) / "assets"
        staging_assets.mkdir(parents=True, exist_ok=True)
        if from_assets_zip is not None:
            snapshots = stage_from_assets_zip(from_assets_zip, staging_assets)
        else:
            snapshots = stage_local_assets(sources, staging_assets)

        # 1. Build slim binary, validate snapshots, and write portable archive.
        slim_exe = build_game(target=target, embed_assets_dir=None)
        if os.name != "nt":
            slim_exe.chmod(slim_exe.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        _verify_slim_binary(slim_exe, snapshots, target=target)

        asset_entries = _staged_asset_entries(staging_assets)
        portable_entries = [(slim_exe, Path(slim_exe.name)), *asset_entries]
        if (ROOT / APP_LICENSE).is_file():
            portable_entries.append((ROOT / APP_LICENSE, APP_LICENSE))
        if plat.startswith("linux-"):
            portable_path = out_dir / f"minecraft-{clean_tag}-{plat}-portable.tar.gz"
            _atomic_write_tar_gz(portable_entries, portable_path, executable_names={slim_exe.name})
        else:
            portable_path = out_dir / f"minecraft-{clean_tag}-{plat}-portable.zip"
            _atomic_write_zip(portable_entries, portable_path)

        # 2. Build single-file standalone executable with embedded snapshots & scenes, then verify in isolated cwd.
        embedded_exe = build_game(target=target, embed_assets_dir=staging_assets)
        exe_suffix = ".exe" if plat.startswith("windows-") else ""
        standalone_path = out_dir / f"minecraft-{clean_tag}-{plat}{exe_suffix}"
        _atomic_copy_file(embedded_exe, standalone_path, executable=not plat.startswith("windows-"))
        _verify_embedded_binary(standalone_path, target=target)

        # 3. On macOS, also build drag-and-drop `.dmg` containing `RustMinecraft.app`.
        dmg_path = None
        if plat.startswith("macos-"):
            candidate_dmg = out_dir / f"minecraft-{clean_tag}-{plat}.dmg"
            dmg_path = build_macos_dmg(standalone_path, clean_tag, candidate_dmg)

        # 4. Unless running a platform-only CI worker job, produce `assets.zip` and `source-with-assets.zip`.
        assets_archive = None
        source_archive = None
        if not platform_only:
            assets_archive = out_dir / f"minecraft-{clean_tag}-assets.zip"
            _atomic_write_zip(asset_entries, assets_archive)

            source_archive = out_dir / f"minecraft-{clean_tag}-source-with-assets.zip"
            write_source_with_assets_archive(snapshots, source_archive, git_ref=git_ref)

    artifacts = ReleaseArtifacts(
        tag=clean_tag,
        platform=plat,
        standalone_binary=standalone_path.resolve(),
        portable_archive=portable_path.resolve(),
        dmg_installer=dmg_path.resolve() if dmg_path else None,
        assets_archive=assets_archive.resolve() if assets_archive else None,
        source_with_assets_archive=source_archive.resolve() if source_archive else None,
    )
    for item in artifacts.all_files():
        size_mb = item.stat().st_size / (1024 * 1024)
        print(f"[产物] {item} ({size_mb:.2f} MiB, sha256={sha256_file(item)[:16]}...)", flush=True)
    return artifacts


def find_gh() -> str:
    found = shutil.which("gh")
    if found:
        return found
    if os.name == "nt":
        candidates = [
            Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "GitHub CLI/gh.exe",
            Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "GitHub CLI/gh.exe",
            Path(os.environ.get("LOCALAPPDATA", "")) / "Programs/GitHub CLI/gh.exe",
        ]
        for candidate in candidates:
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError(
        "未找到 GitHub CLI (gh)。请先安装（例如 winget install --id GitHub.cli）并执行 gh auth login。"
    )


def _git_stdout(*args: str) -> str:
    run = subprocess.run(
        ["git", *args],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        encoding="utf-8",
        check=True,
    )
    return run.stdout.strip()


def preflight_github_publish(tag: str, *, allow_dirty: bool = False) -> tuple[str, str, str]:
    """Verify `gh` login, clean git tree, and tag consistency before running expensive release builds."""
    clean_tag = validate_tag(tag)
    gh = find_gh()
    auth = subprocess.run([gh, "auth", "status"], cwd=ROOT)
    if auth.returncode != 0:
        raise RuntimeError("gh 尚未登录 GitHub；请先在终端执行 `gh auth login` 完成授权后再试。")

    if not allow_dirty:
        dirty = _git_stdout("status", "--porcelain")
        if dirty:
            raise RuntimeError(
                "当前 Git 工作区存在未提交的改动。由于跨平台构建在 GitHub Actions 按远端提交编译，"
                "请先 `git commit`（或显式传 --allow-dirty）后再发布:\n" + dirty
            )

    head_sha = _git_stdout("rev-parse", "HEAD")
    existing_tag_Check = subprocess.run(
        ["git", "rev-parse", "-q", "--verify", f"refs/tags/{clean_tag}^{{commit}}"],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        encoding="utf-8",
    )
    if existing_tag_Check.returncode == 0:
        tag_sha = existing_tag_Check.stdout.strip()
        if tag_sha != head_sha:
            raise RuntimeError(
                f"本地标签 `{clean_tag}` 已指向旧提交 {tag_sha[:8]}（当前 HEAD 为 {head_sha[:8]}）；"
                f"请使用新版本号（例如 --publish v...）或先手动删除旧标签。"
            )
    branch = _git_stdout("branch", "--show-current")
    return gh, head_sha, branch


def publish_github_release(
    *,
    tag: str,
    out_dir: Path,
    packs: list[Path] | None = None,
    no_packs: bool = False,
    draft: bool = False,
    prerelease: bool = False,
    notes: str | None = None,
    notes_file: Path | None = None,
    allow_dirty: bool = False,
    trigger_ci: bool = True,
    wait_ci: bool = False,
    keep_local: bool = False,
) -> ReleaseArtifacts:
    if notes is not None and notes_file is not None:
        raise ValueError("--notes 与 --notes-file 不能同时指定")
    resolved_notes_file = None
    if notes_file is not None:
        resolved_notes_file = notes_file.resolve()
        if not resolved_notes_file.is_file():
            raise ValueError(f"{resolved_notes_file}: 找不到发布说明文件")
    clean_tag = validate_tag(tag)
    gh, head_sha, branch = preflight_github_publish(clean_tag, allow_dirty=allow_dirty)

    artifacts = build_release_bundle(
        tag=clean_tag,
        out_dir=out_dir,
        packs=packs,
        no_packs=no_packs,
        git_ref=head_sha,
    )

    # Ensure tag exists locally at HEAD and push branch + tag to origin before creating the Release.
    tag_exists = (
        subprocess.run(
            ["git", "rev-parse", "-q", "--verify", f"refs/tags/{clean_tag}"],
            cwd=ROOT,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ).returncode
        == 0
    )
    if not tag_exists:
        subprocess.run(["git", "tag", clean_tag, head_sha], cwd=ROOT, check=True)

    push_refs = [f"refs/tags/{clean_tag}"]
    if branch:
        push_refs.insert(0, branch)
    print(f"正在推送 Git 提交与标签 ({', '.join(push_refs)}) 到 origin...", flush=True)
    subprocess.run(["git", "push", "origin", *push_refs], cwd=ROOT, check=True)

    files = [str(p) for p in artifacts.all_files()]
    exists = (
        subprocess.run(
            [gh, "release", "view", clean_tag],
            cwd=ROOT,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ).returncode
        == 0
    )
    if exists:
        print(f"GitHub Release `{clean_tag}` 已存在，正在覆盖上传产物...", flush=True)
        subprocess.run([gh, "release", "upload", clean_tag, *files, "--clobber"], cwd=ROOT, check=True)
        if resolved_notes_file is not None:
            subprocess.run(
                [gh, "release", "edit", clean_tag, "--notes-file", str(resolved_notes_file)],
                cwd=ROOT,
                check=True,
            )
        elif notes is not None:
            subprocess.run([gh, "release", "edit", clean_tag, "--notes", notes], cwd=ROOT, check=True)
    else:
        print(f"正在创建 GitHub Release `{clean_tag}` 并上传本机产物与资产包...", flush=True)
        create_cmd = [
            gh,
            "release",
            "create",
            clean_tag,
            *files,
            "--verify-tag",
            "--title",
            f"RustMinecraft {clean_tag}",
        ]
        if draft:
            create_cmd.append("--draft")
        if prerelease:
            create_cmd.append("--prerelease")
        if resolved_notes_file is not None:
            create_cmd.extend(["--notes-file", str(resolved_notes_file)])
        elif notes is not None:
            create_cmd.extend(["--notes", notes])
        else:
            create_cmd.append("--generate-notes")
        subprocess.run(create_cmd, cwd=ROOT, check=True)

    if trigger_ci and (ROOT / ".github/workflows" / WORKFLOW_FILE).is_file():
        workflow_ref = branch or "main"
        dispatch_cmd = [
            gh,
            "workflow",
            "run",
            WORKFLOW_FILE,
            "--ref",
            workflow_ref,
            "-f",
            f"tag={clean_tag}",
            "-f",
            f"skip_platform={artifacts.platform}",
        ]
        print(
            f"正在触发 GitHub Actions 三端构建工作流 ({WORKFLOW_FILE}, 跳过已上传的 {artifacts.platform})...",
            flush=True,
        )
        dispatched = False
        last_error = None
        for attempt in range(3):
            res = subprocess.run(dispatch_cmd, cwd=ROOT, stderr=subprocess.PIPE, encoding="utf-8")
            if res.returncode == 0:
                dispatched = True
                break
            last_error = res.stderr.strip()
            time.sleep(2)
        if not dispatched:
            raise RuntimeError(f"触发远端跨平台构建工作流失败: {last_error}")

        if wait_ci:
            _watch_latest_workflow_run(gh, workflow_ref)
        else:
            print(
                f"远端 macOS / Linux / Windows 构建已启动！可用 `{Path(gh).name} run list --workflow {WORKFLOW_FILE}` 查看进度。",
                flush=True,
            )

    view = subprocess.run(
        [gh, "release", "view", clean_tag, "--json", "url"],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        encoding="utf-8",
        check=False,
    )
    if view.returncode == 0 and view.stdout.strip():
        url = json.loads(view.stdout).get("url")
        if url:
            print(f"Release 地址: {url}", flush=True)
    if not keep_local:
        cleanup_published_artifacts(artifacts, out_dir)
    return artifacts


def _watch_latest_workflow_run(gh: str, branch: str):
    run_id = None
    for _ in range(10):
        time.sleep(3)
        probe = subprocess.run(
            [
                gh,
                "run",
                "list",
                "--workflow",
                WORKFLOW_FILE,
                "--branch",
                branch,
                "--limit",
                "1",
                "--json",
                "databaseId,status",
            ],
            cwd=ROOT,
            stdout=subprocess.PIPE,
            encoding="utf-8",
            check=False,
        )
        if probe.returncode == 0 and probe.stdout.strip():
            items = json.loads(probe.stdout)
            if items:
                run_id = str(items[0]["databaseId"])
                break
    if run_id:
        subprocess.run([gh, "run", "watch", run_id, "--exit-status"], cwd=ROOT, check=True)


def build_parser() -> argparse.ArgumentParser:
    default_tag = f"v{cargo_version()}"
    parser = argparse.ArgumentParser(
        description="打包便携归档、单文件内嵌程序、资产包与源码+资产包，并可通过 gh 发布到 GitHub Releases。",
        epilog=(
            "示例:\n"
            "  python tools/package_release.py                          # 自动收集 assets/pbr/*.sqlite，在本机生成全部发行产物\n"
            "  python tools/package_release.py --publish v0.1.0         # 打包并推送到 GitHub Releases，同时触发三端自动构建\n"
            "  python tools/package_release.py --publish v0.1.0 --wait  # 发布并等待远端 macOS/Linux 构建全部挂入 Release\n"
            "  python tools/package_release.py --pack a.sqlite --output dist/minecraft.zip  # 仅生成单个便携 ZIP"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "--pack",
        type=Path,
        action="append",
        help="显式指定 v2 SQLite 资源包；按传入顺序叠加。省略时默认自动收集 assets/pbr/*.sqlite",
    )
    parser.add_argument(
        "--no-packs",
        action="store_true",
        help="不打包任何外部 .sqlite 资源包，仅包含内置模型/贴图与固定场景",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="单文件便携 ZIP 模式：仅输出一个便携式游戏 ZIP（向后兼容模式）",
    )
    parser.add_argument(
        "--tag",
        default=default_tag,
        help=f"发行版本标签（默认 {default_tag}）",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        help="完整发行产物输出目录（默认 dist/releases/<tag>/）",
    )
    parser.add_argument(
        "--publish",
        nargs="?",
        const="",
        metavar="TAG",
        help="打包后通过 gh CLI 发布到 GitHub Releases（可直接传版本号如 --publish v0.1.0，或配合 --tag）",
    )
    parser.add_argument("--draft", action="store_true", help="创建 GitHub Release 草稿（Draft）")
    parser.add_argument("--prerelease", action="store_true", help="标记为预发布版本（Pre-release）")
    parser.add_argument("--notes", help="自定义 Release 说明文本（省略则由 GitHub 自动生成提交说明）")
    parser.add_argument("--notes-file", type=Path, help="从 Markdown 文件读取多行 Release 发布说明")
    parser.add_argument("--allow-dirty", action="store_true", help="允许在工作区有未提交改动时按当前 HEAD 发布")
    parser.add_argument("--no-ci", action="store_true", help="发布到 GitHub 后不触发 GitHub Actions 跨平台构建")
    parser.add_argument("--wait", action="store_true", help="等待远端 GitHub Actions 跨平台构建完成")
    parser.add_argument(
        "--keep-local",
        action="store_true",
        help="发布到 GitHub 后保留本地 dist/releases/<tag>/ 产物（默认上传成功后自动清理本地打包文件与旧版本目录）",
    )
    parser.add_argument(
        "--from-assets-zip",
        type=Path,
        help="（供 CI 使用）直接从已上传校验过的 *-assets.zip 解包资产进行编译，不再读取本机 assets/pbr/",
    )
    parser.add_argument("--target", help="（供跨目标构建使用）Cargo target triple，例如 aarch64-apple-darwin")
    parser.add_argument(
        "--platform-only",
        action="store_true",
        help="仅产出当前目标平台的单文件可执行程序、便携包（及 macOS .dmg），不重复生成 assets.zip 与源码包",
    )
    return parser


def main(argv: list[str] | None = None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        tag = args.publish if args.publish else args.tag
        if args.output is not None:
            if args.publish is not None:
                raise ValueError(
                    "--output 单文件 ZIP 模式不能与 --publish 同时使用；发布请使用默认目录或 --out-dir"
                )
            sources = resolve_pack_sources(args.pack, no_packs=args.no_packs)
            package(sources, args.output, allow_empty=args.no_packs)
            return

        out_dir = args.out_dir or (RELEASES_DIR / validate_tag(tag))
        if args.publish is not None:
            publish_github_release(
                tag=tag,
                out_dir=out_dir,
                packs=args.pack,
                no_packs=args.no_packs,
                draft=args.draft,
                prerelease=args.prerelease,
                notes=args.notes,
                notes_file=args.notes_file,
                allow_dirty=args.allow_dirty,
                trigger_ci=not args.no_ci,
                wait_ci=args.wait,
                keep_local=args.keep_local,
            )
        else:
            build_release_bundle(
                tag=tag,
                out_dir=out_dir,
                packs=args.pack,
                no_packs=args.no_packs,
                from_assets_zip=args.from_assets_zip,
                target=args.target,
                platform_only=args.platform_only,
            )
    except (OSError, ValueError, sqlite3.Error, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Packaging failed: {error}\n")


if __name__ == "__main__":
    main()
