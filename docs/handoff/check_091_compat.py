"""Python 3.12+: check_091_compat.py OLD_CLI CANDIDATE_CLI EXAMPLES_DIR NEW_OUTPUT_DIR

All projects, media, logs and failure evidence stay under the new directory.
"""
import copy
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import traceback
import wave


FORGE = 'org.rizzdaw.forge'
SCORE = 'org.rizzdaw.forge-score'
MIX = 'org.rizzdaw.mix'
MARK = 'org.rizzdaw.compat-check'
SENTINEL = {'future': [None, False, 17, {'nested': ['keep 🎼', 0.125]}]}


def sha(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def save(path, obj):
    with path.open('x', encoding='utf-8') as f:
        json.dump(obj, f, indent=2, allow_nan=False)
    return path


def read(path):
    return json.loads(path.read_bytes())


def check(ok, context):
    if not ok:
        raise AssertionError(context)


def same(actual, expected, context):
    if actual != expected:
        raise AssertionError(f'{context}: got {actual!r}, expected {expected!r}')


def snapshot(folder):
    return {str(p.relative_to(folder)): sha(p) if p.is_file() else None
            for p in sorted(folder.rglob('*'))}


def lead(project):
    track, = (t for t in project['tracks'] if t['name'] == 'Lead')
    return track


def preserved(base, actual, level, tag):
    # Compare to the input, never to another output of the same serializer.
    same(lead(actual)['volume_db'], level, tag + ' volume')
    same([t['id'] for t in actual['tracks']], [t['id'] for t in base['tracks']], tag)
    for a, b in zip(actual['tracks'], base['tracks'], strict=True):
        for key in ('name', 'clips', 'devices', MIX, FORGE, MARK):
            same(a.get(key), b.get(key), f'{tag} {b["name"]} {key}')
    same(actual['master']['devices'], base['master']['devices'], tag + ' master')
    # Save As may normalize the absolute path and media table order.
    def media(p):
        return sorted(({k: v for k, v in m.items() if k != 'abs_path'}
                       for m in p['media']), key=lambda m: m['id'])
    same(media(actual), media(base), tag + ' media')


def backing(path, project):
    clip, = lead(project)['clips']
    m, = (m for m in project['media'] if m['id'] == clip['media'])
    wav = (path.parent / m['rel_path']).resolve(strict=True)
    check(wav.is_relative_to(path.parent) and wav.stat().st_size > 1024, wav)
    return m['blake3'], sha(wav)


def suite(old, new, examples, out):
    work = out / 'disposable projects'
    logs = out / 'logs'
    home = out / 'home'
    for folder in (work, logs, home):
        folder.mkdir()
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(('RIZZ', 'CLAP_', 'VST', 'XDG_'))}
    for key in ('HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME',
                'XDG_CACHE_HOME', 'XDG_DATA_HOME', 'TEMP', 'TMP', 'TMPDIR'):
        env[key] = str(home)
    save(out/'inputs.json', {'argv': sys.argv, 'cwd': str(work), 'python': sys.version,
                             'sha256': {str(p): sha(p) for p in (old, new, Path(__file__))}})
    check(sha(old) != sha(new), 'identical CLI binaries')

    def run(tag, exe, *args, reject=None):
        cmd = list(map(str, (exe, *args)))
        stdout, stderr = logs/(tag+'.stdout'), logs/(tag+'.stderr')
        save(logs/(tag+'.command.json'), {'argv': cmd, 'cwd': str(work), 'reject': reject})
        with stdout.open('xb') as f, stderr.open('xb') as e:
            result = subprocess.run(cmd, cwd=work, env=env, shell=False, timeout=600,
                                    stdin=subprocess.DEVNULL, stdout=f, stderr=e)
        code = result.returncode
        save(logs/(tag+'.result.json'), {'code': code, 'stdout': sha(stdout), 'stderr': sha(stderr)})
        if reject:
            same(code, 64, tag+' exit')
            same(stdout.read_bytes(), b'', tag+' stdout')
            same(read(stderr), {'version': 1, 'ok': False, 'error': {
                'code': 'invalid_action', 'index': 0, 'message': reject}}, tag)
        else:
            same(code, 0, tag)
        return stdout

    def recipe(name, **action):
        return save(work/(name+'.json'), {'version': 1, 'actions': [{'track': 'Lead', **action}]})

    mix1 = recipe('mix1', op='mix', volume_db=-6)
    mix2 = recipe('mix2', op='mix', volume_db=-8)
    edit = recipe('change-position', op='forge', set={'osc1.pos': 0.62})
    wobble = recipe('wobble', op='wobble', pattern=['1/4','1/8','1/8T','1/16'],
                    step='1/4', depth=0.7, vowel=False, bars=[1,4])
    prism = work/'prism.json'
    shutil.copyfile(examples/'forge/prism-relay.recipe.json', prism)

    audio = {}

    def render(tag, path):
        hashes = []
        for name, exe in [('old', old), ('new', new)]:
            wav = work/f'{tag}-{name}.wav'
            run(tag+'-'+name, exe, 'render', path, wav, '--range', 4, '--rate', 48000,
                '--block', 512, '--pcm24')
            with wave.open(str(wav), 'rb') as stream:
                same(stream.getparams()[:3], (2, 3, 48000), tag+' format')
                frames = stream.getnframes()
                pcm = stream.readframes(frames)
            check(frames > 0 and len(pcm) == frames * 6, tag+' empty/truncated WAV')
            for offset in (2, 5):
                check(any(0 < b < 255 for b in pcm[offset::6]), tag+' silent channel')
            hashes.append(sha(wav))
        same(*hashes, tag + ' WAV parity')
        audio[tag] = hashes[0]
        return hashes[0]

    def rounds(tag, src):
        base = read(src)['project']
        for kind, ext in [('json', '.rizz.json'), ('bin', '.rizz')]:
            key = tag+'-'+kind
            mid = src.with_name(key+ext)
            returned = src.with_name(key+'-returned.rizz.json')
            run(key+'-save', new, 'apply', src, mix1, mid)
            if kind == 'json':
                preserved(base, read(mid)['project'], -6, key)
            render(key+'-saved', mid)
            digest = sha(mid)
            run(key+'-return', old, 'apply', mid, mix2, returned)
            same(sha(mid), digest, key + ' source changed')
            project = read(returned)['project']
            preserved(base, project, -8, key+' return')
            yield key, returned, project

    def historical():
        folder = work/'Afterglow'
        shutil.copytree(examples/'afterglow', folder)
        data = read(folder/'Afterglow-Mix.rizz.json')
        p = data['project']
        check(any(t.get(MIX, {}).get('output') for t in p['tracks']), 'missing original routing')
        t = lead(p)
        t[MARK] = SENTINEL
        t['clips'][0][MARK] = SENTINEL
        # The historical mix has no inserts. Exercise real device identity too.
        t['devices'].append({'id': 'b79885b2-c35d-4de2-a370-9973633f7473',
                             'type': 'builtin.gain_pan', 'enabled': False, MARK: SENTINEL})
        src = save(folder/'Extended.rizz.json', data)
        original = snapshot(folder)
        for key, path, _ in rounds('historical', src):
            run(key+'-inspect', new, 'inspect', path)
            check(render(key, path) != audio[key+'-saved'], key+' mix edit had no effect')
        for name, digest in original.items():
            if digest:
                same(sha(folder/name), digest, name)

    def make_song():
        folder = work/'Prism'
        run('seed', new, 'new-song', folder, '--bars', 4, '--bpm', 120)
        src = folder/'Lead.rizz.json'
        run('convert', new, 'apply', folder/'Song.rizz', prism, src)
        return src

    def editable(src):
        for key, path, p in rounds('editable', src):
            track = lead(p)
            expected = copy.deepcopy(track[FORGE])
            patch = expected['patch']
            check(len(patch['route']) == 3 and patch['set']['osc1.pos'] != 0.62, key)
            patch['set']['osc1.pos'] = 0.62
            score = track['clips'][0][SCORE]
            check(score['clips'] and score['device'] == expected['id'], key+' score')
            before = backing(path, p)
            sound = render(key+'-before', path)
            check(sound != audio[key+'-saved'], key+' mix edit had no effect')
            target = path.with_name(key+'-changed.rizz.json')
            digest = sha(path)
            run(key+'-apply', new, 'apply', path, edit, target)
            after = read(target)['project']
            updated = lead(after)
            same(updated['id'], track['id'], key+' owner')
            same(updated[FORGE], expected, key+' patch/slot/routes')
            updated_score = updated['clips'][0][SCORE]
            for field in ('version', 'device', 'clips'):
                same(updated_score[field], score[field], key+' score '+field)
            check(updated_score['renderKey'] != score['renderKey'], key+' stale render key')
            check(all(a != b for a, b in zip(before, backing(target, after))), key+' stale WAV')
            reopened = read(run(key+'-reopen', new, 'inspect', target))
            same(lead(reopened)['forge']['patch'], patch, key+' reopened patch')
            check(render(key+'-after', target) != sound, key+' unchanged render')
            same(sha(path), digest, key+' source')
            same(backing(path, p), before, key+' previous backing')

    def opaque(src):
        data = read(src)
        slot = lead(data['project'])[FORGE]
        slot.update(version=99, sentinel=SENTINEL)
        future = save(src.with_name('Future.rizz.json'), data)
        original = backing(future, data['project'])
        for key, path, project in rounds('opaque', future):
            same(json.dumps(lead(project)[FORGE], sort_keys=True),
                 json.dumps(slot, sort_keys=True), key+' opaque envelope')
            same(backing(path, project), original, key+' opaque backing')
            check(render(key, path) != audio[key+'-saved'], key+' mix edit had no effect')
            previous = snapshot(path.parent)
            forbidden = path.with_name(key+'-forbidden.rizz.json')
            for change, reason in [(edit, 'Cannot replace an existing instrument'),
                                   (wobble, 'track: cannot edit an opaque Forge instrument')]:
                run(key+'-reject-'+change.stem, new, 'apply', path, change, forbidden, reject=reason)
                check(not forbidden.exists(), forbidden)
                same(snapshot(path.parent), previous, key+' refusal wrote project artifacts')

    failures = []
    def case(name, fn):
        try:
            result = fn()
        except Exception:
            failures.append(name)
            save(out/(name+'.json'), {'passed': False, 'traceback': traceback.format_exc()})
            return None
        save(out/(name+'.json'), {'passed': True})
        return result

    case('historical', historical)
    src = case('setup', make_song)
    if src:
        original = snapshot(src.parent)
        case('editable', lambda: editable(src))
        case('opaque', lambda: opaque(src))
        for name, digest in original.items():
            if digest:
                same(sha(src.parent/name), digest, name)
    check(not failures, f'failed cases: {failures}')
    for tag in ('historical', 'historical-saved', 'editable-saved', 'editable-before',
                'editable-after', 'opaque', 'opaque-saved'):
        name, _, suffix = tag.partition('-')
        stem = name + '-{}' + ('-' + suffix if suffix else '')
        same(audio[stem.format('bin')], audio[stem.format('json')], tag+' container parity')
    for kind in ('bin', 'json'):
        same(audio['opaque-'+kind], audio['editable-'+kind+'-before'], kind+' opaque playback')
    save(out/'renders.json', audio)


if __name__ == '__main__':
    if len(sys.argv) != 5 or sys.version_info < (3, 12):
        sys.exit(__doc__)
    old, new, examples, output = (Path(a).resolve() for a in sys.argv[1:])
    check(not output.is_relative_to(examples), 'output must be outside examples')
    output.mkdir(mode=0o700)
    try:
        suite(old, new, examples, output)
    except BaseException:
        save(output/'failure.json', {'traceback': traceback.format_exc()})
        raise
    finally:
        save(output/'manifest.json', snapshot(output))
    save(output/'success.json', {'manifest_sha256': sha(output/'manifest.json')})
    print('Historical, editable Forge and opaque Forge compatibility checks passed:', output)
