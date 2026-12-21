"""Compare two content-addressed RizzDAW release payload manifests.

Python 3.10+. The comparison is payload-based: archive timestamps, input file
names and host-specific paths are intentionally excluded. This lets reviewers
compare a ZIP with its extracted tree or independently produced rebuilds.
"""

import argparse
from collections import Counter
from datetime import datetime, timezone
import json
from pathlib import Path
import sys


MAX_EXAMPLES = 50


def load_manifest(path):
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise ValueError(f"cannot load {path}: {exc}") from exc
    if manifest.get("schema_version") != 1 or manifest.get("tool") != "build_release_manifest":
        raise ValueError(f"not a schema-1 build_release_manifest report: {path}")
    if not isinstance(manifest.get("files"), list):
        raise ValueError(f"manifest has no files list: {path}")
    return manifest


def identity(record):
    return (
        record.get("path"), record.get("size"), record.get("sha256"),
        record.get("link_target"), record.get("link"), record.get("kind"),
    )


def multiset(manifest):
    return Counter(identity(record) for record in manifest["files"])


def describe(key):
    path, size, sha256, link_target, link, kind = key
    return {
        "path": path,
        "size": size,
        "sha256": sha256,
        "link_target": link_target,
        "link": link,
        "kind": kind,
    }


def missing_entries(left, right):
    rows = []
    for key, count in sorted((left - right).items()):
        for _ in range(count):
            rows.append(describe(key))
    return rows


def same_file(left, right):
    try:
        return left.samefile(right)
    except OSError:
        return left.resolve() == right.resolve()


def compare(left, right):
    left_files, right_files = multiset(left), multiset(right)
    only_left = missing_entries(left_files, right_files)
    only_right = missing_entries(right_files, left_files)
    checks = [
        {
            "name": "payload-digest",
            "status": "passed" if left.get("payload_sha256") == right.get("payload_sha256") else "failed",
            "left": left.get("payload_sha256"),
            "right": right.get("payload_sha256"),
        },
        {
            "name": "artifact-count",
            "status": "passed" if left.get("artifact_count") == right.get("artifact_count") else "failed",
            "left": left.get("artifact_count"),
            "right": right.get("artifact_count"),
        },
        {
            "name": "total-bytes",
            "status": "passed" if left.get("total_bytes") == right.get("total_bytes") else "failed",
            "left": left.get("total_bytes"),
            "right": right.get("total_bytes"),
        },
        {
            "name": "kind-counts",
            "status": "passed" if left.get("kind_counts") == right.get("kind_counts") else "failed",
            "left": left.get("kind_counts"),
            "right": right.get("kind_counts"),
        },
        {
            "name": "file-multiset",
            "status": "passed" if not only_left and not only_right else "failed",
            "left_only_count": len(only_left),
            "right_only_count": len(only_right),
        },
    ]
    return {
        "schema_version": 1,
        "tool": "compare_release_manifests",
        "generated_utc": datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z"),
        "left": {
            "release_version": left.get("release_version"),
            "source_revision": left.get("source_revision"),
            "input": left.get("input"),
        },
        "right": {
            "release_version": right.get("release_version"),
            "source_revision": right.get("source_revision"),
            "input": right.get("input"),
        },
        "checks": checks,
        "left_only": only_left[:MAX_EXAMPLES],
        "right_only": only_right[:MAX_EXAMPLES],
        "examples_truncated": max(0, len(only_left) - MAX_EXAMPLES) + max(0, len(only_right) - MAX_EXAMPLES),
        "ok": all(check["status"] == "passed" for check in checks),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("left", type=Path, help="first build_release_manifest JSON")
    parser.add_argument("right", type=Path, help="second build_release_manifest JSON")
    parser.add_argument("--json", type=Path, help="write machine-readable comparison report")
    args = parser.parse_args()
    if args.json and (same_file(args.json, args.left) or same_file(args.json, args.right)):
        print("FAIL: --json output must not overwrite an input manifest", file=sys.stderr)
        return 2
    try:
        report = compare(load_manifest(args.left), load_manifest(args.right))
    except ValueError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    payload = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(payload, encoding="utf-8")
    else:
        print(payload, end="")
    state = "passed" if report["ok"] else "failed"
    print(f"compare_release_manifests: {state}", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
