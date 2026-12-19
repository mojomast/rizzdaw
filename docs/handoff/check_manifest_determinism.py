#!/usr/bin/env python3
"""RE-PROV-08 deterministic manifest fixtures.

Proves with synthetic files only (no new package): shuffled file order yields
an identical payload digest, while a missing entry or changed bytes fail.
Offline; no host reruns.
"""
import argparse
import json
import sys
import tempfile
import zipfile
from hashlib import sha256
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_release_manifest  # noqa: E402

SYNTHETIC_FILES = {
    "payload/rizzdaw.exe": b"SYNTHETIC-PE-BYTES\x00\x01\x02" * 64,
    "payload/third_party_licenses.md": b"# synthetic licenses\nMIT text\n",
    "payload/docs/read-me.txt": b"read me first\n",
    "payload/samples/kick.wav": b"RIFF" + b"\x00" * 512,
    "payload/schema/project.schema.json": b'{"schema":1}',
}


def sha256_bytes(data):
    return sha256(data).hexdigest()


def add(checks, code, ok, detail):
    checks.append({"code": code, "status": "passed" if ok else "failed", "detail": detail})
    return bool(ok)


def write_tree(root, order):
    root = Path(root)
    for key in order:
        target = root / key
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(SYNTHETIC_FILES[key])
    return root


def write_zip(path, order):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for key in order:
            archive.writestr(key, SYNTHETIC_FILES[key])
    return Path(path)


def manifest(path):
    return build_release_manifest.build_manifest(path, "rizzdaw-0.9.1", "0.9.1-synthetic", "0" * 40)


def validate():
    checks = []
    context = {}
    ok = True

    with tempfile.TemporaryDirectory() as tmp:
        forward = sorted(SYNTHETIC_FILES)
        shuffled = list(reversed(forward))
        assert forward != shuffled

        # Directory trees: same content, different creation order.
        tree_a = write_tree(Path(tmp) / "tree-a", forward)
        tree_b = write_tree(Path(tmp) / "tree-b", shuffled)
        ma, mb = manifest(tree_a), manifest(tree_b)
        same = ma["payload_sha256"] == mb["payload_sha256"] and ma["files"] == mb["files"]
        context["tree_payload_sha256"] = ma["payload_sha256"]
        ok &= add(checks, "manifest-shuffled-tree-identical", same,
                  "shuffled creation order in directory trees yields byte-identical file records and payload digest"
                  if same else "tree order changed the digest")

        # ZIPs: same entries, different central-directory insertion order.
        zip_a = write_zip(Path(tmp) / "a.zip", forward)
        zip_b = write_zip(Path(tmp) / "b.zip", shuffled)
        za, zb = manifest(zip_a), manifest(zip_b)
        same = za["payload_sha256"] == zb["payload_sha256"] and za["files"] == zb["files"]
        cross = za["payload_sha256"] == ma["payload_sha256"]
        context["zip_payload_sha256"] = za["payload_sha256"]
        context["zip_input_sha256_differ"] = za["input"]["sha256"] != zb["input"]["sha256"]
        ok &= add(checks, "manifest-shuffled-zip-identical", same,
                  "shuffled ZIP entry order yields identical payload digest even though container bytes differ"
                  if same else "ZIP entry order changed the digest")
        ok &= add(checks, "manifest-tree-zip-equivalent", cross,
                  "extracted tree and ZIP of the same payload share one payload digest"
                  if cross else "tree/ZIP digests diverge")

        # Missing entry must fail equality.
        missing_dir = Path(tmp) / "tree-missing"
        write_tree(missing_dir, forward[:-1])
        mm = manifest(missing_dir)
        differs = mm["payload_sha256"] != ma["payload_sha256"] and mm["artifact_count"] == ma["artifact_count"] - 1
        ok &= add(checks, "manifest-missing-entry-fails", differs,
                  "dropping one entry changes the payload digest and artifact count"
                  if differs else "missing entry did not change the manifest")

        # Changed bytes (same length) must fail equality.
        changed_dir = Path(tmp) / "tree-changed"
        write_tree(changed_dir, forward)
        target = changed_dir / "payload/docs/read-me.txt"
        original = target.read_bytes()
        target.write_bytes(bytes([original[0] ^ 0xFF]) + original[1:])
        mc = manifest(changed_dir)
        changed = mc["payload_sha256"] != ma["payload_sha256"]
        record = next(r for r in mc["files"] if r["path"].endswith("read-me.txt"))
        base = next(r for r in ma["files"] if r["path"].endswith("read-me.txt"))
        size_same = record["size"] == base["size"] and record["sha256"] != base["sha256"]
        ok &= add(checks, "manifest-changed-bytes-fails", changed and size_same,
                  "same-length byte change keeps size but changes content hash and payload digest"
                  if changed and size_same else "changed bytes did not change the digest")

        # Control: re-measuring the unchanged tree reproduces the digest exactly.
        repeat = manifest(tree_a)
        ok &= add(checks, "manifest-repeat-identical", repeat["payload_sha256"] == ma["payload_sha256"],
                  "re-measuring an unchanged tree reproduces the exact digest"
                  if repeat["payload_sha256"] == ma["payload_sha256"] else "repeat measurement diverged")

    return ok, checks, context


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json")
    args = parser.parse_args()
    ok, checks, context = validate()
    passed = sum(1 for row in checks if row["status"] == "passed")
    for row in checks:
        print(f"{row['status'].upper()} {row['code']}: {row['detail']}")
    print(f"manifest-determinism: {passed} passed, {len(checks) - passed} failed")
    result = {
        "tool": "check_manifest_determinism",
        "schema_version": 1,
        "ok": ok,
        "passed_count": passed,
        "failed_count": len(checks) - passed,
        "checks": checks,
        **context,
    }
    if args.json:
        Path(args.json).write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
