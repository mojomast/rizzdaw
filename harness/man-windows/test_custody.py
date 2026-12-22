"""Synthetic controls; no access to existing evidence, devices, credentials or media."""
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import custody


class Controls(unittest.TestCase):
    def setUp(self):
        # Retain the synthetic sandbox; never remove user artifacts.
        self.base = Path(tempfile.mkdtemp(prefix='wsp2-custody-')).resolve()
        self.repo = self.base / 'checkout'
        self.repo.mkdir()
        self.git('init', '-q')
        self.folder = self.repo / 'harness' / 'man-windows'
        self.folder.mkdir(parents=True)
        (self.folder / '.gitignore').write_bytes(Path(__file__).with_name('.gitignore').read_bytes())
        self.git('add', '--', 'harness/man-windows/.gitignore')
        for _ in range(2):
            self.git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
                     '-c', 'commit.gpgSign=false', 'commit', '--allow-empty', '-qm', 'control')

    def git(self, *args):
        return subprocess.check_output(['git', '-C', self.repo, *args], stderr=subprocess.PIPE)

    def test_local_and_summary(self):
        with patch.object(custody, 'local_app_data', return_value=self.base):
            for _ in range(2):
                self.assertEqual(custody.record([self.repo], 'launch', 'BLOCKED', 'synthetic raw'),
                                 '{"result": "BLOCKED", "stage": "launch"}')
        files = list(self.base.glob('RizzDAW-WSP2-local-only/*/local.txt'))
        self.assertEqual(len(files), 2)
        self.assertTrue(all(f.read_text() == 'synthetic raw' for f in files))
        self.assertEqual(self.git('status', '--porcelain', '--ignored'), b'')

    def test_git_and_parent_escape(self):
        for path in [self.repo, self.folder, self.repo / '..', Path('relative')]:
            with self.assertRaises(custody.Blocked):
                custody.fresh(path)

    def test_existing_link(self):
        alias = self.base / 'RizzDAW-WSP2-local-only'
        alias.symlink_to(self.repo, target_is_directory=True)
        with self.assertRaises(custody.Blocked):
            custody.fresh(self.base)

    def test_dirty_and_forced_stage(self):
        evidence = self.folder / 'evidence'
        evidence.mkdir()
        (evidence / 'control.json').write_text('{}')
        self.git('add', '-A')
        self.assertFalse(self.git('diff', '--cached', '--name-only'))
        with self.assertRaises(custody.Blocked):
            custody.guard(self.repo)
        self.git('add', '-f', '--', 'harness/man-windows/evidence/control.json')
        with self.assertRaises(custody.Blocked):
            custody.guard(self.repo)

    def test_no_free_text_summary(self):
        for stage, result in [('launch', 'PASS\nraw'), ('unknown', 'FAIL'), ('launch', 1)]:
            with self.assertRaises(custody.Blocked):
                custody.summary(stage, result)

    def test_post_write_drift(self):
        with patch.object(custody, 'local_app_data', return_value=self.base), \
             patch.object(custody, 'guard', side_effect=[b'first', b'second']):
            with self.assertRaises(custody.Blocked):
                custody.record([self.repo], 'custody', 'PASS', 'synthetic')


if __name__ == '__main__':
    unittest.main()
