import sqlite3
import subprocess
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile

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

        def build():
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
