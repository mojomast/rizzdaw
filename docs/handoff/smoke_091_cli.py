"""Run the bundled CLI and Prism Relay tutorial in a trusted extraction (Python 3.12+)."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

from check_091_assets import asset, check


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def lead(state):
    tracks = [track for track in state['tracks'] if track['name'] == 'Lead']
    require(len(tracks) == 1, 'expected exactly one Lead track')
    return tracks[0]['forge']


def executable(root, name):
    path = asset(root, name + ('.exe' if os.name == 'nt' else ''))
    with path.open('rb') as stream:
        header = stream.read(64)
        if os.name == 'nt':
            require(len(header) == 64 and header[:2] == b'MZ', f'{name}: missing DOS header')
            stream.seek(int.from_bytes(header[60:64], 'little'))
            pe = stream.read(26)
            require(pe[:6] == b'PE\0\0\x64\x86' and pe[24:26] == b'\x0b\x02'
                    and (int.from_bytes(pe[22:24], 'little') & 0x2002) == 2,
                    f'{name}: expected x64 PE executable')
        else:
            require(header[:6] == b'\x7fELF\x02\x01' and header[18:20] == b'\x3e\0'
                    and header[16:18] in (b'\x02\0', b'\x03\0') and os.access(path, os.X_OK),
                    f'{name}: expected executable x86-64 ELF')
    return path


def check_presets(presets):
    require(isinstance(presets, list) and len(presets) == 128, 'expected 128 Forge presets')
    require(all(isinstance(p, dict) and isinstance(p.get('name'), str) and p['name'].strip()
                and isinstance(p.get('macros'), bool) for p in presets), 'invalid Forge preset')
    require(len({p['name'] for p in presets}) == 128, 'duplicate Forge preset name')
    require(sum(p['macros'] for p in presets) == 48, 'expected 48 macro presets')
    require(any(p['name'] == 'Wobble 1/8T' and p['bank'] == 'Wobble' and p['macros']
                for p in presets), 'missing Wobble 1/8T macro preset')


def check_generation(plan, title, bars, count):
    require((plan['pack']['meta']['name'], plan['bars'], plan['seed']) == (title, bars, 7),
            f'{title}: wrong generated pack, bars or seed')
    clips, recipe = plan['clips'], plan['recipe']
    require(isinstance(clips, list) and len(clips) == count, f'{title}: expected {count} clips')
    actions = recipe['actions']
    require(recipe['version'] == 1 and isinstance(actions, list) and 0 < len(actions) <= 128
            and all(isinstance(a, dict) and isinstance(a.get('op'), str) and a['op'] for a in actions),
            f'{title}: invalid recipe')
    require([(a['track'], a['clip']) for a in actions if a['op'] == 'clip'] ==
            [(c['track'], c['name']) for c in clips], f'{title}: recipe does not match clips')
    for clip in clips:
        start, length = clip['start_ticks'], clip['length_ticks']
        require(0 <= start < start + length <= bars * 3840, f'{title}: clip outside song')


def snapshot(folder):
    # Include empty directories. Reject links before hashing any file contents.
    require(not folder.is_symlink() and not folder.is_junction(), f'linked song folder: {folder}')
    entries = {}
    for path in folder.iterdir():
        require(not path.is_symlink() and not path.is_junction(), f'linked song entry: {path}')
        if path.is_dir():
            entries[path] = None
            entries.update(snapshot(path))
        else:
            require(path.is_file(), f'unexpected song entry: {path}')
            entries[path] = digest(path)
    return entries


def smoke(root, version, work):
    desktop = executable(root, 'rizzdaw')
    cli = executable(root, 'rizzdaw-cli')
    studio = executable(root, 'studio')
    desktop_hash, cli_hash, studio_hash = digest(desktop), digest(cli), digest(studio)
    require(len({desktop_hash, cli_hash, studio_hash}) == 3,
            'desktop, CLI and Studio binaries are not distinct')
    print(f'{desktop.name} sha256={desktop_hash}')
    print(f'{studio.name} sha256={studio_hash}')
    env = {key: val for key, val in os.environ.items()
           if not key.upper().startswith(('RIZZ', 'CLAP_', 'VST'))}
    profile = work / 'Empty profile'
    profile.mkdir()
    for key in ('HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME',
                'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'TMP', 'TEMP', 'TMPDIR'):
        env[key] = str(profile)

    def run(*args):
        result = subprocess.run([cli, *args], cwd=work, env=env, timeout=180,
                                stdin=subprocess.DEVNULL, capture_output=True)
        if result.returncode:
            detail = (result.stderr or result.stdout).decode('utf-8', 'replace')
            raise ValueError(f'{args[0]} exited {result.returncode}: {detail[-1000:]}')
        return result.stdout

    def query(*args):
        data = json.loads(run(*args))
        require(data['ok'] is True and data['version'] == 1, f'{args[0]}: expected v1 success')
        return data

    reported = run('--version').decode().strip()
    require(reported == f'rizzdaw-cli {version}', f'expected CLI {version}, got {reported!r}')
    print(f'{reported} sha256={cli_hash}')
    catalog = query('actions')
    require(catalog['ppq'] == 960 and any(a['op'] == 'forge' for a in catalog['actions']),
            'missing Forge action or unexpected PPQ')
    check_presets(catalog['forge_presets'])
    for folder, title, bars, count in [('minimal', 'Glass Orchard', 4, 3),
                                       ('dubstep', 'Pressure Lock', 64, 47)]:
        directory = root / 'examples/styles' / folder
        pack = query('style', '--check', directory)
        require((pack['name'], pack['bars']) == (title, bars), f'wrong style: {folder}')
        plan = query('style', '--generate', directory, '--seed', '7')
        check_generation(plan, title, bars, count)

    recipe = root / 'examples/forge/prism-relay.recipe.json'
    action, = json.loads(recipe.read_bytes())['actions']
    patch = {'version': 1, 'set': action['set'], 'route': action['route']}
    require(patch['set']['osc1.warp.mode'] == 'sync-aa'
            and patch['set']['osc2.warp.mode'] == 'mirror-aa'
            and len(patch['route']) == 3, 'unexpected Prism Relay patch')
    song = work / 'Prism'
    original, edited = song / 'Song.rizz', song / 'Lead.rizz'
    new = query('new-song', song, '--bars', '4', '--bpm', '120')
    require((new['bars'], new['bpm']) == (4, 120) and 'Lead' in new['tracks']
            and original.samefile(new['project']), 'wrong starter project')

    initial = snapshot(song)
    for verb, args in [('plan', []), ('apply', [edited])]:
        result = query(verb, original, recipe, *args)
        require(result['dry_run'] is (verb == 'plan') and result['actions'] == 1
                and result['changed'] is True and result['source_revision'] == new['revision'],
                f'{verb}: unexpected revision or action count')
        require(lead(result['state'])['patch'] == patch, f'{verb}: patch mismatch')
        if verb == 'plan':
            require(snapshot(song) == initial, 'dry run modified the song folder')
    require(edited.samefile(result['output']), 'wrong saved project')
    reopened = query('inspect', edited)
    require(reopened['revision'] == result['revision'] and reopened['read_only'] is False
            and lead(reopened) == lead(result['state']), 'reopened Forge slot changed')

    def render(project, block):
        wav = work / f'{project.stem}-{block}.wav'
        run('render', project, wav, '--range', '4', '--rate', '48000', '--pcm24', '--block', str(block))
        with wave.open(str(wav), 'rb') as stream:
            require(stream.getparams()[:4] == (2, 3, 48000, 384000), 'expected 8 s of stereo PCM24')
            pcm = stream.readframes(384000)
        require(len(pcm) == 384000 * 6, 'short render')
        # Check each channel above the dither floor using the high byte of each sample.
        for channel in (2, 5):
            require(any(0 < b < 255 for b in pcm[channel::6]), 'silent channel')
        return hashlib.sha256(pcm).hexdigest()

    audio = render(edited, 64)
    require(render(edited, 4096) == audio, 'block size changed the render')
    require(render(original, 512) != audio, 'Forge edit made no audible-data change')
    require(initial.items() <= snapshot(song).items(), 'starter files or directories changed')
    print(f'OK: styles, Forge presets, plan/apply/reopen, 384000 frames, PCM sha256={audio}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path, help='trusted release folder containing the CLI')
    parser.add_argument('--expect-version', default='0.9.1')
    args = parser.parse_args()
    if sys.version_info < (3, 12):
        parser.error('Python 3.12+ is needed to read extensible PCM WAVs')
    try:
        root = args.root.resolve(strict=True)
        errors = check(root)
        require(not errors, '\n'.join(dict.fromkeys(errors)))
        with tempfile.TemporaryDirectory(prefix='RizzDAW smoke ') as temp:
            smoke(root, args.expect_version, Path(temp).resolve())
    except (OSError, ValueError, TypeError, KeyError, EOFError, wave.Error, subprocess.TimeoutExpired) as exc:
        print(f'FAIL: {exc}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
