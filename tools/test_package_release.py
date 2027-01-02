from contextlib import closing
from pathlib import Path
import sqlite3
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZIP_DEFLATED, ZipFile

from tools import package_release as release


class PackageTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.pack = self.root / 'live #1.sqlite'
        self.output = self.root / 'game.zip'
        self.exe = self.root / 'minecraft'
        self.exe.write_bytes(b'game')
        self.db = sqlite3.connect(self.pack)
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
            INSERT INTO meta VALUES ('format_version', '2'), ('kind', 'pack');
            CREATE TABLE sqlar(name TEXT PRIMARY KEY, mode INT, mtime INT, sz INT, data BLOB);
            CREATE TABLE block_roster(block_id, sort_order, mode, all_material);
            PRAGMA journal_mode=WAL;
            PRAGMA wal_autocheckpoint=0;
            INSERT INTO block_roster VALUES ('stone', 0, 'all', '');
        """)

    def test_validates_and_ships_same_ordered_wal_snapshots_without_later_edits(self):
        self.assertGreater(Path(str(self.pack) + '-wal').stat().st_size, 0)
        overlay = self.root / 'earlier alphabetically.sqlite'
        with closing(sqlite3.connect(overlay)) as other:
            self.db.backup(other)
            other.execute("UPDATE block_roster SET block_id='ice'")
            other.commit()
        checked = {}

        def build(**kwargs):
            self.db.execute("UPDATE block_roster SET block_id='during_build'")
            self.db.commit()
            return self.exe

        def validate(args, *, cwd, check):
            self.assertEqual(args[:4], [self.exe, 'pack', 'check', '--combine'])
            self.assertTrue(check)
            self.assertEqual(cwd, release.ROOT)
            self.assertEqual([p.name for p in args[4:]], ['0000.sqlite', '0001.sqlite'])
            for path, block in zip(args[4:], ['stone', 'ice']):
                self.assertNotIn(path, [self.pack, overlay])
                with closing(release.open_pack(path)) as db:
                    self.assertEqual(db.execute('SELECT block_id FROM block_roster').fetchall(), [(block,)])
                    self.assertEqual(db.execute('PRAGMA journal_mode').fetchone(), ('delete',))
                checked[f'assets/pbr/{path.name}'] = path.read_bytes()

        write_archive = release.write_archive

        def after_validation(entries, output):
            self.assertEqual(len(checked), 2)
            self.db.execute("UPDATE block_roster SET block_id='after_validation'")
            self.db.commit()
            overlay.unlink()
            write_archive(entries, output)

        with patch.object(release, 'build_game', side_effect=build), \
                patch.object(release.subprocess, 'run', side_effect=validate) as run, \
                patch.object(release, 'write_archive', side_effect=after_validation):
            release.package([self.pack, overlay], self.output)
        run.assert_called_once()
        with ZipFile(self.output) as archive:
            allowed = {'minecraft', 'assets/fonts/DejaVuSansMono-LICENSE.txt', *checked}
            if (release.ROOT / 'LICENSE').is_file():
                allowed.add('LICENSE')
            allowed.update(f'assets/scenes/{p.name}' for p in (release.ROOT / 'assets/scenes').glob('*.scene'))
            self.assertCountEqual(archive.namelist(), allowed)
            for name, data in checked.items():
                self.assertEqual(archive.read(name), data)
        self.assertEqual(self.db.execute('PRAGMA journal_mode').fetchone(), ('wal',))

    def test_game_rejects_snapshot_before_writing_any_zip(self):
        self.output.write_bytes(b'previous')
        self.db.execute("UPDATE block_roster SET all_material='missing'")
        self.db.commit()

        def reject(args, **kwargs):
            self.assertEqual(args[:4], [self.exe, 'pack', 'check', '--combine'])
            with closing(release.open_pack(args[4])) as db:
                self.assertEqual(db.execute('SELECT all_material FROM block_roster').fetchone(), ('missing',))
            raise subprocess.CalledProcessError(2, args)

        with patch.object(release, 'build_game', return_value=self.exe), \
                patch.object(release.subprocess, 'run', side_effect=reject), \
                patch.object(release, 'write_archive') as write:
            with self.assertRaises(subprocess.CalledProcessError):
                release.package([self.pack], self.output)
            write.assert_not_called()
        self.assertEqual(self.output.read_bytes(), b'previous')

    def test_invalid_sources_and_destination_cannot_clobber_input_or_output(self):
        self.output.write_bytes(b'previous')
        with patch.object(release, 'build_game') as build:
            for sources, output in [([], self.output), ([self.pack, self.pack], self.output),
                                    ([self.pack], self.pack), ([self.root / 'missing.sqlite'], self.output)]:
                with self.subTest(sources=sources), self.assertRaises(ValueError):
                    release.package(sources, output)
            build.assert_not_called()
        self.assertEqual(self.output.read_bytes(), b'previous')
        self.assertEqual(self.db.execute('PRAGMA integrity_check').fetchone(), ('ok',))

    def test_zip_failure_removes_temporary_file_and_preserves_previous_archive(self):
        self.output.write_bytes(b'previous')
        before = set(self.root.iterdir())
        with patch.object(release, 'build_game', return_value=self.exe), \
                patch.object(release.subprocess, 'run'), \
                patch.object(ZipFile, 'write', side_effect=OSError('disk full')):
            with self.assertRaisesRegex(OSError, 'disk full'):
                release.package([self.pack], self.output)
        self.assertEqual(set(self.root.iterdir()), before)
        self.assertEqual(self.output.read_bytes(), b'previous')

    def test_auto_discovers_local_packs_in_game_priority_order(self):
        assets_dir = self.root / 'assets'
        pbr_dir = assets_dir / 'pbr'
        pbr_dir.mkdir(parents=True)
        for name in ['zzz.sqlite', 'materials.sqlite', 'base.sqlite', 'aaa.sqlite', 'local.sqlite']:
            with closing(sqlite3.connect(pbr_dir / name)) as copy_db:
                self.db.backup(copy_db)
        (pbr_dir / 'ignore.txt').write_text('not a pack', encoding='utf-8')

        discovered = release.resolve_pack_sources(None, assets_root=assets_dir)
        self.assertEqual(
            [p.name for p in discovered],
            ['base.sqlite', 'local.sqlite', 'materials.sqlite', 'aaa.sqlite', 'zzz.sqlite'],
        )
        self.assertEqual(release.resolve_pack_sources(None, no_packs=True, assets_root=assets_dir), [])
        with self.assertRaises(ValueError):
            release.resolve_pack_sources([self.pack], no_packs=True, assets_root=assets_dir)

        empty_assets = self.root / 'empty_assets'
        (empty_assets / 'pbr').mkdir(parents=True)
        with self.assertRaises(ValueError):
            release.resolve_pack_sources(None, assets_root=empty_assets)

    def test_build_release_bundle_creates_standalone_portable_assets_and_source_packages(self):
        slim_bin = self.root / 'slim_minecraft.exe'
        embedded_bin = self.root / 'embedded_minecraft.exe'
        slim_bin.write_bytes(b'slim-binary')
        embedded_bin.write_bytes(b'embedded-binary-with-assets')
        out_dir = self.root / 'dist_out'
        embedded_stage_files = []
        commands = []

        def fake_build(*, target=None, embed_assets_dir=None):
            if embed_assets_dir is None:
                return slim_bin
            embedded_stage_files.extend(
                sorted(p.relative_to(embed_assets_dir).as_posix() for p in embed_assets_dir.rglob('*') if p.is_file())
            )
            return embedded_bin

        def fake_run(cmd, **kwargs):
            commands.append((cmd, kwargs.get('cwd')))
            if cmd[:2] == ['git', 'archive']:
                out_zip = Path(cmd[cmd.index('--output') + 1])
                with ZipFile(out_zip, 'w', ZIP_DEFLATED) as zf:
                    zf.writestr('Cargo.toml', '[package]\nname = "minecraft"\n')
            return subprocess.CompletedProcess(cmd, 0, '', '')

        with patch.object(release, 'build_game', side_effect=fake_build), \
                patch.object(release, 'host_target_triple', return_value='x86_64-pc-windows-msvc'), \
                patch.object(release.subprocess, 'run', side_effect=fake_run):
            artifacts = release.build_release_bundle(
                tag='v0.1.0',
                out_dir=out_dir,
                packs=[self.pack],
            )

        self.assertIn('pbr/0000.sqlite', embedded_stage_files)
        self.assertIn('fonts/DejaVuSansMono-LICENSE.txt', embedded_stage_files)
        self.assertEqual(artifacts.standalone_binary.read_bytes(), b'embedded-binary-with-assets')
        self.assertEqual(artifacts.standalone_binary.name, 'minecraft-v0.1.0-windows-x86_64.exe')

        with ZipFile(artifacts.portable_archive) as portable_zf:
            self.assertIn('slim_minecraft.exe', portable_zf.namelist())
            self.assertIn('assets/pbr/0000.sqlite', portable_zf.namelist())
            if (release.ROOT / 'LICENSE').is_file():
                self.assertIn('LICENSE', portable_zf.namelist())
            self.assertEqual(portable_zf.read('slim_minecraft.exe'), b'slim-binary')

        with ZipFile(artifacts.assets_archive) as assets_zf:
            self.assertIn('assets/pbr/0000.sqlite', assets_zf.namelist())
            self.assertIn('assets/fonts/DejaVuSansMono-LICENSE.txt', assets_zf.namelist())

        with ZipFile(artifacts.source_with_assets_archive) as src_zf:
            self.assertIn('Cargo.toml', src_zf.namelist())
            self.assertIn('assets/pbr/0000.sqlite', src_zf.namelist())

        check_embedded_calls = [
            (cmd, cwd) for cmd, cwd in commands if len(cmd) >= 4 and cmd[1:4] == ['pack', 'check', '--embedded']
        ]
        self.assertEqual(len(check_embedded_calls), 1)
        self.assertNotEqual(Path(check_embedded_calls[0][1]).resolve(), release.ROOT.resolve())

    def test_ci_platform_only_linux_tar_gz_and_zip_slip_rejection(self):
        assets_zip = self.root / 'minecraft-v0.1.0-assets.zip'
        snap = self.root / '0000.sqlite'
        release.snapshot_pack(self.pack, snap)
        with ZipFile(assets_zip, 'w', ZIP_DEFLATED) as zf:
            zf.write(snap, 'assets/pbr/0000.sqlite')
            zf.writestr('assets/fonts/DejaVuSansMono-LICENSE.txt', 'license')

        linux_slim = self.root / 'minecraft'
        linux_embedded = self.root / 'minecraft_embedded'
        linux_slim.write_bytes(b'elf-slim')
        linux_embedded.write_bytes(b'elf-embedded')

        with patch.object(
            release,
            'build_game',
            side_effect=lambda *, target=None, embed_assets_dir=None: linux_slim if embed_assets_dir is None else linux_embedded,
        ), patch.object(release, 'host_target_triple', return_value='x86_64-pc-windows-msvc'):
            artifacts = release.build_release_bundle(
                tag='v0.1.0',
                out_dir=self.root / 'ci_out',
                from_assets_zip=assets_zip,
                target='x86_64-unknown-linux-gnu',
                platform_only=True,
            )

        self.assertIsNone(artifacts.assets_archive)
        self.assertIsNone(artifacts.source_with_assets_archive)
        self.assertEqual(artifacts.standalone_binary.name, 'minecraft-v0.1.0-linux-x86_64')
        self.assertEqual(artifacts.portable_archive.name, 'minecraft-v0.1.0-linux-x86_64-portable.tar.gz')
        with tarfile.open(artifacts.portable_archive, 'r:gz') as tf:
            exe_member = tf.getmember('minecraft')
            self.assertEqual(exe_member.mode, 0o755)
            pack_member = tf.getmember('assets/pbr/0000.sqlite')
            self.assertEqual(pack_member.mode, 0o644)

        evil_zip = self.root / 'evil-assets.zip'
        with ZipFile(evil_zip, 'w', ZIP_DEFLATED) as zf:
            zf.writestr('../escape.sqlite', 'bad')
        with self.assertRaises(ValueError):
            release.stage_from_assets_zip(evil_zip, self.root / 'unpacked')

    def test_publish_github_release_aborts_on_dirty_tree_and_publishes_clean_tree(self):
        with patch.object(release, 'find_gh', return_value='gh'), \
                patch.object(release, 'build_release_bundle') as bundle, \
                patch.object(release.subprocess, 'run') as run:
            def dirty_git(cmd, **kwargs):
                if cmd[:2] == ['gh', 'auth']:
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                if cmd[:3] == ['git', 'status', '--porcelain']:
                    return subprocess.CompletedProcess(cmd, 0, ' M src/main.rs\n', '')
                raise AssertionError(f'unexpected call: {cmd}')

            run.side_effect = dirty_git
            with self.assertRaisesRegex(RuntimeError, '未提交'):
                release.publish_github_release(tag='v0.1.0', out_dir=self.root / 'pub')
            bundle.assert_not_called()

        pub_dir = self.root / 'releases' / 'v0.1.0'
        old_dir = self.root / 'releases' / 'v0.0.9'
        pub_dir.mkdir(parents=True)
        old_dir.mkdir(parents=True)
        (old_dir / 'minecraft-v0.0.9-assets.zip').write_bytes(b'old')
        fake_file = pub_dir / 'minecraft-v0.1.0-windows-x86_64.exe'
        fake_file.write_bytes(b'exe')
        unrelated_plugin = self.root / 'mc_pbr_manager-6.0.1.zip'
        unrelated_plugin.write_bytes(b'plugin')
        fake_artifacts = release.ReleaseArtifacts(
            tag='v0.1.0',
            platform='windows-x86_64',
            standalone_binary=fake_file,
            portable_archive=fake_file,
            assets_archive=fake_file,
            source_with_assets_archive=fake_file,
        )
        recorded = []

        def clean_calls(cmd, **kwargs):
            recorded.append(cmd)
            if cmd[:2] == ['gh', 'auth']:
                return subprocess.CompletedProcess(cmd, 0, '', '')
            if cmd[:3] == ['git', 'status', '--porcelain']:
                return subprocess.CompletedProcess(cmd, 0, '', '')
            if cmd[:3] == ['git', 'rev-parse', 'HEAD']:
                return subprocess.CompletedProcess(cmd, 0, 'deadbeef12345678\n', '')
            if cmd[:3] == ['git', 'rev-parse', '-q']:
                return subprocess.CompletedProcess(cmd, 1, '', '')
            if cmd[:3] == ['git', 'branch', '--show-current']:
                return subprocess.CompletedProcess(cmd, 0, 'main\n', '')
            if cmd[:3] == ['gh', 'release', 'view'] and '--json' not in cmd:
                return subprocess.CompletedProcess(cmd, 1, '', '')
            if cmd[:3] == ['gh', 'release', 'view'] and '--json' in cmd:
                return subprocess.CompletedProcess(cmd, 0, '{"url":"https://github.com/example/releases/v0.1.0"}', '')
            return subprocess.CompletedProcess(cmd, 0, '', '')

        notes_md = self.root / 'notes.md'
        notes_md.write_text('# v0.1.0\nInitial release\n', encoding='utf-8')

        with patch.object(release, 'find_gh', return_value='gh'), \
                patch.object(release, 'RELEASES_DIR', self.root / 'releases'), \
                patch.object(release, 'build_release_bundle', return_value=fake_artifacts), \
                patch.object(release.subprocess, 'run', side_effect=clean_calls):
            release.publish_github_release(tag='v0.1.0', out_dir=pub_dir, notes_file=notes_md)

        self.assertFalse(fake_file.exists())
        self.assertFalse(pub_dir.exists())
        self.assertFalse(old_dir.exists())
        self.assertTrue(unrelated_plugin.exists())

        self.assertTrue(any(c[:3] == ['git', 'tag', 'v0.1.0'] for c in recorded))
        self.assertTrue(any(c[:3] == ['git', 'push', 'origin'] for c in recorded))
        create_calls = [c for c in recorded if c[:4] == ['gh', 'release', 'create', 'v0.1.0']]
        self.assertEqual(len(create_calls), 1)
        self.assertIn('--notes-file', create_calls[0])
        self.assertTrue(any(c[:4] == ['gh', 'workflow', 'run', 'release.yml'] for c in recorded))


if __name__ == '__main__':
    unittest.main()
