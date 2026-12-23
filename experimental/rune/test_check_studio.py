import json
import tomllib
import unittest
from unittest.mock import patch

import check_studio as gate


class StudioGate(unittest.TestCase):
    def test_only_pinned_git_revisions_permitted(self):
        lock = (gate.HERE / 'Cargo.lock').read_text()
        root = (gate.ROOT / 'deny.toml').read_text()
        scoped = tomllib.loads(gate.policy(lock, root))
        self.assertEqual(set(scoped['sources']['allow-git']), set(gate.PINS))
        for pin in gate.PINS.values():
            with self.assertRaises(ValueError):
                gate.policy(lock.replace(pin, '0' * 40, 1), root)

    def test_ordinary_binary_cannot_fill_test_slot(self):
        lines = [json.dumps(dict(reason='compiler-artifact', target=dict(name=name),
                                 profile=dict(test=name != 'studio'), executable=name))
                 for name in gate.SMOKE]
        with self.assertRaisesRegex(ValueError, 'Missing'):
            gate.artifacts('\n'.join(lines))

    def test_ignored_or_renamed_is_not_coverage(self):
        row = ''.join(f'{name}: test\n' for name in gate.SMOKE['rizzdaw_rune'])
        for lists in [(row, row), ('other: test\n', ''), (row + row, '')]:
            with patch.object(gate, 'run', side_effect=lists), self.assertRaises(ValueError):
                gate.discover('rizzdaw_rune', gate.HERE / 'Cargo.toml', {})

    def test_full_run_cannot_silently_skip_an_empty_target(self):
        with patch.object(gate, 'discover', return_value=set()), \
                self.assertRaisesRegex(ValueError, 'empty: zero runnable tests'):
            gate.exercise({'empty': 'example'}, True)

    def test_zero_matches_with_success_exit_is_rejected(self):
        with patch.object(gate, 'discover', return_value=set(gate.SMOKE['studio'])), \
                patch.object(gate, 'run', return_value='running 0 tests'), \
                self.assertRaisesRegex(ValueError, 'unexpected executed set'):
            gate.exercise({'studio': 'example'}, False)
