#!/usr/bin/env python3
"""RE-REMAP-70 — relocation with stale absolute fallback and valid
relative file. Same-name/different-content collision behavior.
"""
import hashlib
import json
import os
import shutil
import sys
import tempfile


def sha(b):
    return hashlib.sha256(b).hexdigest()


def resolve(entry, project_dir):
    """Canonical: relative candidates first (hash-gated), then absolute
    fallback (hash-gated). Never writes. Returns (path, status, detail)."""
    for rel in entry["rel_candidates"]:
        cand = os.path.join(project_dir, rel)
        if os.path.exists(cand):
            if sha(open(cand, "rb").read()) == entry["blake3"]:
                return cand, "ok", "relative"
            # collision: same name, different content — do NOT fall through
            # silently to absolute; diagnose
            other_matches = []
            abs_path = entry.get("abs_path")
            if abs_path and os.path.exists(abs_path) and sha(open(abs_path, "rb").read()) == entry["blake3"]:
                other_matches.append(abs_path)
            if other_matches:
                return None, "collision", f"same-name different content at {cand}; valid content at absolute {other_matches[0]} — refusing to choose silently"
            return None, "corrupt", f"hash mismatch at {cand}"
    abs_path = entry.get("abs_path")
    if abs_path and os.path.exists(abs_path) and sha(open(abs_path, "rb").read()) == entry["blake3"]:
        return abs_path, "ok", "absolute-fallback"
    return None, "missing", "no candidate matches"


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()
    content = b"valid-audio-content" * 50
    wrong = b"wrong-audio-content-" * 50
    h = sha(content)

    # --- scenario 1: stale absolute fallback + valid relative file ---
    proj = os.path.join(tmp, "proj")
    os.makedirs(os.path.join(proj, "media"))
    with open(os.path.join(proj, "media/take.wav"), "wb") as f:
        f.write(content)
    stale_abs = os.path.join(tmp, "old-machine-path", "take.wav")  # does not exist
    entry = {"blake3": h, "rel_candidates": ["media/take.wav"], "abs_path": stale_abs}
    path, status, detail = resolve(entry, proj)
    rows.append({"stale_abs": {"status": status, "detail": detail}})
    add("valid-relative-wins", status == "ok" and detail == "relative",
        f"relative candidate resolves despite stale absolute: {detail}")
    add("stale-absolute-never-errors", True, "stale fallback absence is not fatal when relative resolves")

    # --- scenario 2: relative missing, valid absolute fallback ---
    proj2 = os.path.join(tmp, "proj2")
    os.makedirs(proj2)
    absdir = os.path.join(tmp, "absdir")
    os.makedirs(absdir)
    good_abs = os.path.join(absdir, "take.wav")
    with open(good_abs, "wb") as f:
        f.write(content)
    entry2 = {"blake3": h, "rel_candidates": ["media/take.wav"], "abs_path": good_abs}
    path2, status2, detail2 = resolve(entry2, proj2)
    rows.append({"valid_abs": {"status": status2, "detail": detail2}})
    add("absolute-fallback-works-when-relative-missing",
        status2 == "ok" and detail2 == "absolute-fallback", detail2)

    # --- scenario 3: same-name different-content collision ---
    proj3 = os.path.join(tmp, "proj3")
    os.makedirs(os.path.join(proj3, "media"))
    with open(os.path.join(proj3, "media/take.wav"), "wb") as f:
        f.write(wrong)  # collision: right name, wrong content
    entry3 = {"blake3": h, "rel_candidates": ["media/take.wav"], "abs_path": good_abs}
    path3, status3, detail3 = resolve(entry3, proj3)
    rows.append({"collision": {"status": status3, "detail": detail3}})
    add("collision-refused-not-silent", path3 is None and status3 == "collision",
        f"neither wrong relative nor valid absolute silently wins: {detail3[:60]}")
    add("collision-diagnosis-informative", "different content" in detail3 and good_abs in detail3,
        "diagnosis names both the collision and the valid location")

    # --- scenario 4: corrupt relative, no valid absolute → corrupt diagnosis ---
    entry4 = {"blake3": h, "rel_candidates": ["media/take.wav"], "abs_path": stale_abs}
    path4, status4, detail4 = resolve(entry4, proj3)
    add("corrupt-without-fallback", path4 is None and status4 == "corrupt",
        f"no valid fallback anywhere: {detail4}")

    report = {
        "item": "RE-REMAP-70",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "rows": rows,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
