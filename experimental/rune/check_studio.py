"""Studio gate (#205). Run with Python 3.11+ in an isolated checkout."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
WORKSPACE = 'workspace-experimental'
MANIFOLD = 'manifold-experimental'
BOTH = f'{WORKSPACE},{MANIFOLD}'
PINS = {
    'https://github.com/anomalyco/rune.git': 'be411453add75cc6c9fae62d627a54d7a4e9a8a3',
    'https://github.com/ShamanicArts/manifold.git': 'cc42fb663b94811eea403b369a63cc8c53659d03',
}
SMOKE = {
    'rizzdaw_rune': ['controller::forge::tests::gold_finch_cutoff_changes_e4_export_and_restores_exact_audio',
                     'controller::browser_preview::tests::clear_discards_queued_project_preview_completion',
                     'controller::save::guarded::worker_commit_keeps_later_edit_dirty_and_refuses_another_session',
                     'controller::save::tests::probe::blocked_commit_leaves_two_recoverable_generations'],
    'studio': ['journey::new_import_save_and_reopen_through_rune_dialogs',
               'drums::tests::channel_actions_preserve_an_uncommitted_mixer_wheel_preview',
               'forge::editor::tests::audition_renders_settled_edits_against_the_clip_score',
               'bottom::tests::devices_actions_share_one_stop_and_leave_close_reachable',
               'browser::tests::moved_project_preview_ignores_replacement_at_original_path',
               'browser::tests::recovered_project_preview_uses_verified_relative_and_absolute_fallback',
               'plugins::inspector::tests::mounted_point_actions_fit_beside_or_below_the_value_and_explain_blocks',
               'grain_panel::instrument::tests::grain_duplicated_and_split_takes_remain_recallable_and_keep_offline_open',
               'grain_panel::instrument::tests::grain_offline_recipe_source_allows_save_and_save_as_for_unrelated_edits',
               'grain_panel::instrument::tests::mounted_grain_print_keeps_capture_live_for_consecutive_reprints'],
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run(*cmd, capture=False, env=None):
    start = time.monotonic()
    result = subprocess.run(cmd, cwd=HERE, env=env, text=True, encoding='utf-8',
                            stdout=subprocess.PIPE if capture else None)
    print(f'{time.monotonic()-start:.2f}s exit={result.returncode}', *cmd, flush=True)
    result.check_returncode()
    return result.stdout


def policy(lock, template):
    sources = {p['source'] for p in tomllib.loads(lock)['package']
               if p.get('source', '').startswith('git+')}
    expected = {f'git+{url}?rev={rev}#{rev}' for url, rev in PINS.items()}
    require(sources == expected, 'Unexpected Studio git source or revision')
    require(template.count('allow-git = []') == 1, 'Review changed root source policy')
    scoped = template.replace('allow-git = []', f'allow-git = {json.dumps(list(PINS))}')
    require(tomllib.loads(scoped)['sources']['unknown-git'] == 'deny', 'Unknown git allowed')
    return scoped


def artifacts(messages):
    found = {}
    for line in messages.splitlines():
        item = json.loads(line)
        if item['reason'] == 'compiler-message':
            print(item['message']['rendered'], file=sys.stderr)
        if item['reason'] != 'compiler-artifact' or not item['executable'] or not item['profile']['test']:
            continue
        key = item['target']['name']
        require(key not in found, f'Duplicate test artifact: {key}')
        found[key] = Path(item['executable'])
    require(SMOKE.keys() <= found.keys(), 'Missing library or Studio test artifact')
    return found


def discover(name, binary, env):
    def listed(*flags):
        text = run(binary, '--list', *flags, env=env, capture=True)
        names = [line[:-6] for line in text.splitlines() if line.endswith(': test')]
        require(len(names) == len(set(names)), f'{name}: duplicate test names')
        return set(names)

    with binary.open('rb') as stream:
        print(name, binary.stat().st_size, hashlib.file_digest(stream, 'sha256').hexdigest())
    all_tests, ignored = listed(), listed('--ignored')
    require(ignored <= all_tests, f'{name}: inconsistent ignored list')
    runnable = all_tests - ignored
    missing = set(SMOKE.get(name, [])) - runnable
    require(not missing, f'{name}: missing or ignored regressions: {sorted(missing)}')
    print(f'{name}: {len(runnable)} runnable, {len(ignored)} ignored', *sorted(ignored))
    return runnable


def regressions(full):
    targets = ['--tests'] if full else ['--lib', '--bin', 'studio']
    cmd = ['cargo', 'test', '--locked', '--features', BOTH, *targets]
    messages = run(*cmd, '--no-run', '--message-format=json-render-diagnostics', capture=True)
    bins = artifacts(messages)
    exercise(bins, full)


def exercise(bins, full):
    require(bins, 'No test artifacts selected')
    print('Headless Studio: physical audition output is not assessed.')
    with tempfile.TemporaryDirectory(prefix='studio-profile-') as temp:
        env = dict(os.environ, HOME=temp, XDG_CONFIG_HOME=temp, XDG_DATA_HOME=temp,
                   XDG_CACHE_HOME=temp, APPDATA=temp, LOCALAPPDATA=temp, USERPROFILE=temp,
                   TMPDIR=temp, TMP=temp, TEMP=temp, RIZZ_TEST_HEADLESS='1')
        expected = {name: discover(name, path, env) for name, path in bins.items()}
        failures = []
        for name, names in expected.items():
            selected = names if full else SMOKE[name]
            require(selected, f'{name}: zero runnable tests selected')
            filters = [] if full else ['--exact', *selected]
            try:
                log = run(bins[name], '--test-threads=1', *filters, capture=True, env=env)
                print(log)
                passed = [line.removeprefix('test ').removesuffix(' ... ok') for line in log.splitlines()
                          if line.startswith('test ') and line.endswith(' ... ok')]
                require(len(passed) == len(selected) and set(passed) == set(selected),
                        f'{name}: unexpected executed set: {set(passed) ^ set(selected)}')
            except subprocess.CalledProcessError as error:
                print(error.stdout)
                failures.append(name)
        require(not failures, f'Failed targets: {failures}')


def changed_format(base):
    paths = run('git', 'diff', '--relative', '--name-only', '-z', '--diff-filter=ACMR',
                base, '--', '*.rs', capture=True)
    extra = run('git', 'ls-files', '--others', '--exclude-standard', '-z', '--', '*.rs', capture=True)
    for path in sorted(set((paths + extra).split('\0')) - {''}):
        run('rustfmt', '--edition', '2024', '--check', '--config', 'skip_children=true', HERE / path)


def dependencies(scoped):
    # Metadata without filters fetches unrelated mobile-only crates even
    # though deny.toml explicitly scopes the graph to desktop platforms.
    targets = tomllib.loads(scoped)['graph']['targets']
    require(set(targets) >= {'x86_64-pc-windows-msvc', 'x86_64-unknown-linux-gnu',
                            'aarch64-apple-darwin'}, 'Missing desktop target')
    filters = [part for target in targets for part in ('--filter-platform', target)]
    offline = ['--offline'] if os.environ.get('CARGO_NET_OFFLINE') == 'true' else []
    with tempfile.TemporaryDirectory(prefix='studio-policy-') as temp:
        config = Path(temp) / 'deny.toml'
        config.write_text(scoped, encoding='utf-8')
        graph = Path(temp) / 'metadata.json'
        graph.write_text(run('cargo', 'metadata', '--locked', *offline, '--format-version=1',
                             '--features', BOTH, *filters, capture=True), encoding='utf-8')
        run('cargo', 'deny', '--config', config, '--metadata-path', graph, '--locked',
            *offline, '--features', BOTH, 'check', 'licenses', 'bans', 'advisories', 'sources')


def verify(mode, base):
    require(run('rustc', '--version', capture=True).startswith('rustc 1.100.1 '), 'Use pinned Rust')
    scoped = policy((HERE / 'Cargo.lock').read_text(), (ROOT / 'deny.toml').read_text())
    meta = json.loads(run('cargo', 'metadata', '--locked', '--no-deps', '--format-version=1', capture=True))
    require(Path(meta['workspace_root']).resolve() == HERE, 'Wrong workspace')
    package, = meta['packages']
    require({'studio', 'rizzdaw_rune'} <= {t['name'] for t in package['targets']}, 'Missing targets')
    require({WORKSPACE, MANIFOLD} <= package['features'].keys(), 'Missing features')
    if mode == 'dependencies':
        dependencies(scoped)
        return
    if mode == 'fast':
        changed_format(base)
        regressions(False)
        return
    if mode == 'preflight':
        run('cargo', 'fmt', '--all', '--', '--check')
        return
    failures = []

    def gate(*cmd, **kwargs):
        try:
            run(*cmd, **kwargs)
        except subprocess.CalledProcessError:
            failures.append(cmd)

    gate('cargo', 'fmt', '--all', '--', '--check')
    if mode == 'integration':
        try:
            dependencies(scoped)
        except subprocess.CalledProcessError as error:
            failures.append(error.cmd)
        for features in ('', WORKSPACE, MANIFOLD, BOTH):
            flags = ['--features', features] if features else []
            gate('cargo', 'check', '--locked', '--all-targets', *flags)
        gate('cargo', 'clippy', '--locked', '--all-targets', '--features', BOTH, '--', '-D', 'warnings')
        gate('cargo', 'build', '--locked', '--release', '--bin', 'studio')
        gate('cargo', 'test', '--locked', '--no-fail-fast', '--', '--test-threads=1',
             env=dict(os.environ, RIZZ_TEST_HEADLESS='1'))
        gate('cargo', 'test', '--locked', '--features', BOTH, '--doc')
    regressions(True)
    require(not failures, f'Failed gates: {failures}')


def state():
    return (run('git', 'status', '--porcelain=v1', '--untracked-files=all', capture=True),
            run('git', 'diff', '--binary', 'HEAD', '--', ':/', capture=True),
            [(p / 'Cargo.lock').read_bytes() for p in (ROOT, HERE)])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['preflight', 'dependencies', 'fast', 'integration'])
    parser.add_argument('--base', default='HEAD^', help='fast format comparison commit')
    parser.add_argument('--require', nargs=2, action='append', default=[], metavar=('TARGET', 'EXACT_NAME'),
                        help='also require a non-ignored library or Studio regression and execute it')
    args = parser.parse_args()
    mode = args.mode
    for target, name in args.require:
        if mode not in ('fast', 'integration') or target not in SMOKE or not name.strip():
            parser.error('--require needs fast/integration, studio or rizzdaw_rune, and an exact name')
        if name not in SMOKE[target]:
            SMOKE[target].append(name)
    os.environ.pop('UPDATE_SNAPSHOTS', None)
    before = state()
    if mode == 'integration':
        require(not before[0], 'Integration requires a clean checkout')
    try:
        verify(mode, args.base)
    finally:
        require(before == state(), 'Studio verification changed the checkout or locks; inspect git status')
