"""Offline receipt preflight. No Cargo, package evaluation or Studio integration."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
from typing import NamedTuple


class Receipt(NamedTuple):
    commit: str
    tree: str
    target: str
    minimum: int
    fixtures: tuple


# mojomast/rizzdaw issue 14, corrected identities in comment 8001711109.
# Fixture names, hashes and target counts: comments 8000733496, 8000876853,
# 8001020111, 8001063622, 8001127597, 8001193451 respectively.
KOTO = 'koto-harp.manifold.json'
VELVET = 'velvet-chamber.manifold.json'
HASHES = {
    KOTO: '9bd8951ffb164a83aafd423cdfa36bfb8953baf222d163462cb8745dfae5703f',
    VELVET: '12402ebf0df245c4b4d20f6a189a00a54932a61600dcbbac80a573e1da0e60c6',
    'runaway-gain-refusal.manifold.json': 'd649df809958b0d610657a40c1afd8f20a03aa2ca77fe2d16953f8348fd2115c',
    'malformed-package-v1.manifold.json': '3e1ca9af52c460c9012ad2becd5a0d4c8b53668fd7bb2da2cabf45565426ddb6',
    'newer-schema-v2.manifold.json': '4a7fe77cc67d6b48aa6f95a6033bb540b0c866ed3b52fdbcbc73371d9350b9b7',
    'koto-harp.pack-requirements.json': '2f943c2a4b4394e4844521a16f46b10868eb0c6ea9a625e80b9569fd76d2a0e0',
    'velvet-chamber.pack-requirements.json': '1b9280aa05eb37b7de3339833b308cf9bc16548cf86fa1be1ad49112aefbd927',
    'pack-requirements-unavailable.json': '230be8843b3c02afc8564aafd646ac3f5602c93b74fa832d2e7a97a93d6e8ea9',
    'pack-requirements-conflict.json': '16d843eff0c26c289052bd9173874f323b763907d217e49de2177512d7dfaa10',
    'koto-harp.preset-bank.json': '45684b16ea244f078a04451c949b17d847b0cfff10ac77c8c77448d947e91fb1',
    'velvet-chamber.preset-bank.json': '7b97f51d4f356ecf139fecb4717da7a7f52c0d239179249e4574278318664403',
    'preset-bank-fault-isolation.json': '32f9b50322e37141c99760ece9ef4248b3f70edd4574a72199b05c37a023f0f6',
}
PRS = {
    8: Receipt('3fc31a84006fc1f67d034c1538c43c34ce09147f', '4f972052731d3fb98abb38f5e5c1e7adbdb2f6ca',
               'native_instrument_pilot', 5, (KOTO,)),
    9: Receipt('3788fea765b7375efb31e953d1874d5c615e4bb9', 'e8c3f1bf385e92a86a7fe21a5c6c76258b230192',
               'native_effect_pilot', 4, (VELVET,)),
    10: Receipt('6cb2a32b31930c737c24fcee9b64bfe4821cdf36', '5958993cffe7629a8fe7183b31f2aa3cac2d4ced',
                'automated_dsp_validation', 2, (KOTO, VELVET, 'runaway-gain-refusal.manifold.json')),
    11: Receipt('c970fb6447056a656eac04444057e0710ea6082f', '5756cbb7ca958b22bdf4d0b291f218f30ce454b7',
                'package_roundtrip', 2, (KOTO, VELVET, 'malformed-package-v1.manifold.json',
                                         'newer-schema-v2.manifold.json')),
    12: Receipt('5fc2ea338a88995f2d560cedffb5c254fe14c7f4', 'bab7d727599d233e62b0b2523b27f178e792307f',
                'pack_requirements_manifest', 2, (KOTO, VELVET, 'koto-harp.pack-requirements.json',
                'velvet-chamber.pack-requirements.json', 'pack-requirements-unavailable.json',
                'pack-requirements-conflict.json')),
    13: Receipt('4c0e339c9591d6656d10c226971b7a69cfc50722', 'e90e5c66008fc8650980f13080da353ad2c89585',
                'portable_preset_bank', 2, (KOTO, VELVET, 'koto-harp.preset-bank.json',
                'velvet-chamber.preset-bank.json', 'preset-bank-fault-isolation.json')),
}
TESTS = Path('crates/manifold-project-js/tests')
ORIGIN = 'https://github.com/ShamanicArts/manifold.git'


def git(root, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_ALLOW_PROTOCOL='', GIT_NO_LAZY_FETCH='1', GIT_NO_REPLACE_OBJECTS='1',
               GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull)
    return subprocess.check_output(['git', '-c', 'core.fsmonitor=false', *args],
                                   cwd=root, env=env, timeout=15)


def check_log(text, target, minimum):
    """Check one supplied Cargo transcript, not its provenance."""
    targets = re.findall(r'(?m)^\s*Running (.+)$', text)
    if len(targets) != 1 or not targets[0].replace('\\', '/').startswith(f'tests/{target}.rs ('):
        raise ValueError('expected one matching integration target')
    counts = re.findall(r'(?m)^running (\d+) tests?$', text)
    results = re.findall(r'(?m)^test result: .*$', text)
    names = re.findall(r'(?m)^test (\S+) \.\.\. ok$', text)
    n = len(names)
    summary = f'test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'
    if (n < max(1, minimum) or len(set(names)) != n or counts != [str(n)] or
            len(results) != 1 or results[0].split('; finished in ')[0] != summary):
        raise ValueError('incomplete or unsuccessful libtest transcript')
    return names


def check(root, pr):
    row = PRS[pr]
    root = root.resolve(strict=True)
    if not (root / '.git').exists() or git(root, 'rev-parse', '--show-prefix') != b'\n':
        raise ValueError('expected checkout root')
    origin = git(root, 'config', '--local', '--get-all', 'remote.origin.url').decode().splitlines()
    if origin not in ([ORIGIN], [ORIGIN[:-4]], ['git@github.com:ShamanicArts/manifold.git']):
        raise ValueError('unexpected origin')
    if git(root, 'rev-parse', 'HEAD', 'HEAD^{tree}').decode().splitlines() != [row.commit, row.tree]:
        raise ValueError('wrong corrected commit/tree')

    def read(relative):
        path = root / TESTS / relative
        if path.resolve(strict=True) != path or not path.is_file():
            raise ValueError(f'not a regular local file: {relative}')
        data = path.read_bytes()
        name = (TESTS / relative).as_posix()
        if data != git(root, 'cat-file', 'blob', f'{row.commit}:{name}'):
            raise ValueError(f'changed checkout bytes: {relative}')
        return data

    digests = {}
    for name in row.fixtures:
        digest = hashlib.sha256(read('fixtures/' + name)).hexdigest()
        if digest != HASHES[name]:
            raise ValueError(f'wrong SHA-256: {name}')
        digests[name] = digest
    source = read(row.target + '.rs').decode()
    names = sorted(set(re.findall(r'(?m)^\s*#\[test\]\s+fn\s+(\w+)\s*\(', source)))
    if len(names) < max(1, row.minimum):
        raise ValueError(f'insufficient static test declarations: {row.target}')
    return dict(pr=pr, commit=row.commit, tree=row.tree, sha256=digests, target=row.target,
                static_test_candidates=names, executed=False, adopted=False,
                scope='companion proposal' if pr >= 12 else 'upstream pilot',
                studio_pin='cc42fb663b94811eea403b369a63cc8c53659d03',
                studio_compatibility='unverified')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('pr', type=int, choices=PRS)
    parser.add_argument('authorized_checkout', type=Path)
    parser.add_argument('--log', type=Path, help='optional plain, combined Cargo transcript')
    args = parser.parse_args()
    try:
        report = check(args.authorized_checkout, args.pr)
        if args.log:
            row = PRS[args.pr]
            report['reported_ok_unattested'] = check_log(args.log.read_text(encoding='utf8'),
                                                         row.target, row.minimum)
        print(json.dumps(report, indent=2))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f'refused: {error}\n')
