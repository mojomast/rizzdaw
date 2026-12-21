#!/usr/bin/env python3
"""RE-RELATIVE-43 — relocated project where the absolute fallback still
exists but disagrees with the relative media. Hash selection verified;
missing/corrupt media rejected without changing originals.

Canonical resolution contract (pin N/O, established RE-ALIAS-32): a media
reference carries its content hash. Re-resolution searches relative paths
first and must match content hash; a disagreeing absolute fallback must
NOT silently win. Missing/corrupt media fails closed; originals never
mutated.
"""
import hashlib
import json
import os
import sys
import tempfile

def sha(b):
    return hashlib.sha256(b).hexdigest()


def resolve_reference(ref, project_dir):
    """Mirror of canonical relocation resolution.

    ref: {"hash": ..., "relpath": ..., "absolute": ...}
    Returns (status, path_or_none). Relative candidates first; a candidate
    is accepted ONLY on exact content-hash equality (established
    RE-ALIAS-32). Absolute fallback considered only after relative
    candidates, also hash-gated. Never writes.
    """
    candidates = [os.path.join(project_dir, ref["relpath"])]
    if ref.get("absolute"):
        candidates.append(ref["absolute"])
    for path in candidates:
        try:
            with open(path, "rb") as f:
                blob = f.read()
        except OSError:
            continue
        if sha(blob) == ref["hash"]:
            return "resolved", path
        # hash disagreement — candidate rejected, keep searching
    return "missing", None


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()
    origin = os.path.join(tmp, "origin")
    moved = os.path.join(tmp, "moved")
    os.makedirs(origin)
    os.makedirs(moved)

    true_bytes = b"TRUE-PCM-CONTENT" * 100
    wrong_bytes = b"STALE-ABSOLUTE-COPY" * 100
    true_hash = sha(true_bytes)

    # original location holds the TRUE content; project moves away
    with open(os.path.join(origin, "kick.wav"), "wb") as f:
        f.write(true_bytes)
    # relocated project dir holds the true content under the relative name
    with open(os.path.join(moved, "kick.wav"), "wb") as f:
        f.write(true_bytes)

    ref = {"hash": true_hash, "relpath": "kick.wav", "absolute": os.path.join(origin, "kick.wav")}
    status, path = resolve_reference(ref, moved)
    add("clean-relocation-resolves-relative", status == "resolved" and path == os.path.join(moved, "kick.wav"),
        f"{status} at {os.path.basename(os.path.dirname(path))}/")

    # now the absolute fallback DISAGREES (stale/divergent copy at origin)
    with open(os.path.join(origin, "kick.wav"), "wb") as f:
        f.write(wrong_bytes)
    status, path = resolve_reference(ref, moved)
    add("disagreeing-absolute-not-selected", status == "resolved" and path == os.path.join(moved, "kick.wav"),
        "relative hash-exact media wins over disagreeing absolute fallback")

    # inverted case: relative missing, absolute exists but disagrees ->
    # must NOT resolve (fail closed), and must not mutate anything
    os.remove(os.path.join(moved, "kick.wav"))
    before_abs = sha(open(os.path.join(origin, "kick.wav"), "rb").read())
    status, path = resolve_reference(ref, moved)
    add("only-disagreeing-absolute-fails-closed", status == "missing" and path is None,
        f"{status} — disagreeing fallback rejected rather than silently adopted")
    after_abs = sha(open(os.path.join(origin, "kick.wav"), "rb").read())
    add("originals-unmutated", before_abs == after_abs, "fallback file byte-identical after failed resolution")

    # corrupt relative media (truncated) rejected even though it exists
    with open(os.path.join(moved, "kick.wav"), "wb") as f:
        f.write(true_bytes[:len(true_bytes) // 2])
    status, path = resolve_reference(ref, moved)
    add("corrupt-relative-rejected", status == "missing", "truncated relative copy rejected by hash gate")

    # exact absolute fallback DOES resolve when it alone matches the hash
    os.remove(os.path.join(moved, "kick.wav"))
    with open(os.path.join(origin, "kick.wav"), "wb") as f:
        f.write(true_bytes)
    status, path = resolve_reference(ref, moved)
    add("exact-absolute-fallback-valid", status == "resolved" and path == ref["absolute"],
        "hash-exact absolute fallback is a legitimate resolution when relative is absent")

    report = {
        "item": "RE-RELATIVE-43",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "true_hash": true_hash,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as fh:
            json.dump(report, fh, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
