"""Inspect Git objects (never the possibly smudged files on disk)."""
import argparse
from pathlib import Path
import subprocess
import sys


def git(*args):
    return subprocess.check_output(['git', *args])


def oversize(tree, approved):
    for entry in git('ls-tree', '-rlz', tree).split(b'\0'):
        if entry:
            meta, path = entry.split(b'\t', 1)
            _, kind, oid, size = meta.split()
            if kind == b'blob' and int(size) > 10_000_000 and oid + b' ' + path not in approved:
                yield f'{tree} {oid.decode()} {int(size)} bytes: {path.decode(errors="replace")!r}'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', help='Check every commit in BASE..HEAD, including merged commits')
    args = parser.parse_args()
    approved = set(Path(__file__).with_name('large-assets.txt').read_bytes().splitlines())
    trees = ['HEAD', git('write-tree').decode().strip()]
    if args.base:
        trees.extend(git('rev-list', f'{args.base}..HEAD').decode().splitlines())
    errors = [item for tree in dict.fromkeys(trees) for item in oversize(tree, approved)]
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


if __name__ == '__main__':
    sys.exit(main())
