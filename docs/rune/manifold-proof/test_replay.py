import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import replay


class Preflight(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.tests = self.root / replay.TESTS
        (self.tests / 'fixtures').mkdir(parents=True)
        self.fixture = self.tests / 'fixtures' / replay.KOTO
        self.fixture.write_bytes(b'{}')
        self.source = self.tests / 'pilot.rs'
        self.source.write_bytes(b'#[test]\nfn smoke() {}\n')
        self.git('init', '-q', '--template=')
        self.git('remote', 'add', 'origin', replay.ORIGIN)
        self.commit()
        for table in (replay.PRS, replay.HASHES):
            ctx = patch.dict(table)
            ctx.start()
            self.addCleanup(ctx.stop)
        replay.HASHES[replay.KOTO] = hashlib.sha256(b'{}').hexdigest()
        replay.PRS[8] = replay.Receipt(*self.identity(), 'pilot', 1, (replay.KOTO,))

    def git(self, *args):
        return replay.git(self.root, *args)

    def commit(self):
        self.git('add', '.')
        self.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                 'commit', '-qm', 'synthetic')

    def identity(self):
        return self.git('rev-parse', 'HEAD', 'HEAD^{tree}').decode().splitlines()

    def test_positive(self):
        result = replay.check(self.root, 8)
        self.assertEqual(result['static_test_candidates'], ['smoke'])
        self.assertFalse(result['executed'])
        self.assertEqual(result['studio_compatibility'], 'unverified')

    def test_wrong_identity(self):
        for field in ('commit', 'tree'):
            with self.subTest(field=field), patch.dict(replay.PRS, {
                    8: replay.PRS[8]._replace(**{field: '0' * 40})}):
                with self.assertRaisesRegex(ValueError, 'commit/tree'):
                    replay.check(self.root, 8)
        self.git('remote', 'set-url', 'origin', replay.ORIGIN + '.other')
        with self.assertRaisesRegex(ValueError, 'origin'):
            replay.check(self.root, 8)

    def test_dirty_and_wrong_digest(self):
        self.fixture.write_bytes(b'{}\n')
        with self.assertRaisesRegex(ValueError, 'checkout bytes'):
            replay.check(self.root, 8)
        self.commit()
        replay.PRS[8] = replay.Receipt(*self.identity(), 'pilot', 1, (replay.KOTO,))
        with self.assertRaisesRegex(ValueError, 'SHA-256'):
            replay.check(self.root, 8)

    def test_missing_and_redirected(self):
        self.fixture.unlink()
        with self.assertRaises(FileNotFoundError):
            replay.check(self.root, 8)
        self.fixture.symlink_to(self.source)
        with self.assertRaisesRegex(ValueError, 'regular'):
            replay.check(self.root, 8)

    def test_no_tests(self):
        self.source.write_bytes(b'// #[test]\nfn helper() {}')
        self.commit()
        replay.PRS[8] = replay.Receipt(*self.identity(), 'pilot', 1, (replay.KOTO,))
        with self.assertRaisesRegex(ValueError, 'insufficient'):
            replay.check(self.root, 8)


class Receipts(unittest.TestCase):
    def test_inventory(self):
        self.assertEqual(list(replay.PRS), list(range(8, 14)))
        self.assertEqual([r.minimum for r in replay.PRS.values()], [5, 4, 2, 2, 2, 2])
        self.assertEqual({f for r in replay.PRS.values() for f in r.fixtures}, set(replay.HASHES))
        self.assertEqual(len(replay.HASHES), 12)
        for digest in replay.HASHES.values():
            self.assertRegex(digest, '^[0-9a-f]{64}$')

    def test_discovery(self):
        log = ('     Running tests/pilot.rs (target/debug/deps/pilot-abc)\nrunning 2 tests\n'
               'test a ... ok\ntest b ... ok\n'
               'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s\n')
        self.assertEqual(replay.check_log(log, 'pilot', 2), ['a', 'b'])
        for old, new in [('pilot.rs', 'other.rs'), ('test b', 'test a'), ('2 passed', '0 passed'),
                         ('0 filtered', '1 filtered'), ('0 ignored', '1 ignored'), ('ok', 'FAILED')]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                replay.check_log(log.replace(old, new), 'pilot', 2)
        with self.assertRaises(ValueError):
            replay.check_log(log.replace('running 2', 'running 0').replace('2 passed', '0 passed')
                       .replace('test a ... ok\ntest b ... ok\n', ''), 'pilot', 2)
