"""Local-only Windows verification receipts. No legacy writer or capture dispatch."""
import ctypes
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import uuid


class Blocked(Exception):
    pass


def require(condition):
    if not condition:
        raise Blocked


def local_app_data():
    # Query the shell instead of trusting TEMP, cwd, or a user-supplied destination.
    require(os.name == 'nt')
    path = ctypes.create_unicode_buffer(260)
    require(ctypes.windll.shell32.SHGetFolderPathW(None, 28, None, 0, path) == 0)
    base = Path(path.value)
    require(re.fullmatch(r'[A-Za-z]:', base.drive) and base.is_absolute())
    require(ctypes.windll.kernel32.GetDriveTypeW(base.anchor) == 3)  # DRIVE_FIXED
    require(base.is_dir())
    return base


def present(path):
    try:
        path.lstat()
        return True
    except FileNotFoundError:
        return False


def local_only(path):
    require(path.is_absolute() and '..' not in path.parts)
    for parent in reversed((path, *path.parents)):
        info = parent.lstat()
        require(stat.S_ISDIR(info.st_mode) and not stat.S_ISLNK(info.st_mode))
        require(not getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)
        require(not present(parent / '.git'))
        require(not (present(parent / 'HEAD') and present(parent / 'objects')))
    require(path.resolve(strict=True) == path)


def git(repo, *args):
    # Fail closed on lookup errors. Don't print git diagnostics or inherit repo overrides.
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith('GIT_')}
    result = subprocess.run(['git', '--no-optional-locks', '-C', str(repo), *args],
                            env=env, capture_output=True, check=False)
    require(result.returncode == 0)
    return result.stdout


def guard(repo):
    require(git(repo, 'rev-parse', '--show-prefix').strip() == b'')
    require(not git(repo, 'ls-files', '--', 'harness/man-windows/evidence'))
    require(not git(repo, 'diff', '--cached', '--name-only', '-z'))
    require(not git(repo, 'status', '--porcelain=v1', '-z', '--untracked-files=all'))
    require(not git(repo, 'ls-files', '-z', '--others', '--', 'harness/man-windows'))
    return git(repo, 'rev-parse', 'HEAD', 'HEAD^{tree}', 'HEAD^')


def fresh(base):
    local_only(base)
    root = base / 'RizzDAW-WSP2-local-only'
    if not present(root):
        root.mkdir(mode=0o700)
    local_only(root)
    run = root / uuid.uuid4().hex
    run.mkdir(mode=0o700)
    local_only(run)
    return run


def summary(stage, outcome):
    require(type(stage) is str and stage in ('custody', 'launch', 'edit', 'playback',
                                            'reopen', 'collect', 'native', 'export'))
    require(type(outcome) is str and outcome in ('PASS', 'FAIL', 'BLOCKED', 'NOT RUN'))
    return json.dumps({'stage': stage, 'result': outcome}, sort_keys=True)


def record(repos, stage, outcome, details):
    """Store local text once. Only the closed-vocabulary result can leave this API."""
    require(repos and type(details) is str)
    message = summary(stage, outcome)
    before = [guard(repo) for repo in repos]
    run = fresh(local_app_data())
    with (run / 'local.txt').open('x', encoding='utf-8') as stream:
        stream.write(details)
    local_only(run)
    require([guard(repo) for repo in repos] == before)
    return message


if __name__ == '__main__':
    try:
        # Self-check only. Never consume a path to an executable, report or recording.
        require(len(sys.argv) == 2)
        print(record([Path(__file__).resolve().parents[2], Path(sys.argv[1]).resolve(strict=True)],
                     'custody', 'PASS', 'Synthetic local-only custody check.'))
    except (Blocked, OSError, ValueError, RuntimeError):
        print(summary('custody', 'BLOCKED'))
        sys.exit(1)
