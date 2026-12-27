import sqlite3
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
        self.exe.touch()
        self.db = sqlite3.connect(self.pack)
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE meta(key, value);
            INSERT INTO meta VALUES ('format_version', '1');
            CREATE TABLE materials(name, resolution);
            CREATE TABLE material_channels(material, channel, state, const_value, data_blob);
            CREATE TABLE block_roster(block_id, mode, all_material);
            CREATE TABLE block_faces(block_id, face, material);
            PRAGMA journal_mode=WAL;
            PRAGMA wal_autocheckpoint=0;
            INSERT INTO block_roster VALUES ('stone', 'all', '');
        """)

    def test_archive_keeps_validated_wal_commit_and_excludes_later_edits(self):
        self.assertGreater(Path(str(self.pack) + '-wal').stat().st_size, 0)

        def build():
            self.db.execute("INSERT INTO block_roster VALUES ('ice', 'all', '')")
            self.db.commit()
            return self.exe

        with patch.object(release, 'build_game', side_effect=build), patch.object(release.subprocess, 'run') as run:
            release.package([self.pack], self.output)
        self.assertEqual(run.call_args.args[0][:2], [self.exe, 'models'])
        self.assertTrue(run.call_args.kwargs['check'])
        with ZipFile(self.output) as archive:
            self.assertEqual(archive.read('assets/models/blocks.mcmodel')[:6], b'MCMD\x01\x00')
            path = archive.extract('assets/pbr/0000.sqlite', self.root)
        with closing(sqlite3.connect(path)) as db:
            self.assertEqual(db.execute('SELECT block_id FROM block_roster').fetchall(), [('stone',)])
            self.assertEqual(db.execute('PRAGMA journal_mode').fetchone(), ('delete',))
        self.assertEqual(self.db.execute('PRAGMA journal_mode').fetchone(), ('wal',))

    def test_invalid_wal_binding_preserves_previous_archive(self):
        self.output.write_bytes(b'previous')
        self.db.execute("UPDATE block_roster SET all_material='missing'")
        self.db.commit()
        with patch.object(release, 'build_game') as build:
            with self.assertRaisesRegex(ValueError, 'unresolved material'):
                release.package([self.pack], self.output)
            build.assert_not_called()
        self.assertEqual(self.output.read_bytes(), b'previous')

    def test_model_validation_failure_preserves_previous_archive(self):
        self.output.write_bytes(b'previous')
        error = release.subprocess.CalledProcessError(2, 'models')
        with patch.object(release, 'build_game', return_value=self.exe), \
                patch.object(release.subprocess, 'run', side_effect=error):
            with self.assertRaises(release.subprocess.CalledProcessError):
                release.package([self.pack], self.output)
        self.assertEqual(self.output.read_bytes(), b'previous')
