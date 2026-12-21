#!/usr/bin/env python3
"""RE-LINK-61 — duplicate basenames in two relative media directories
across relocation. Verify both hashes; refusal or diagnosis of swapped
files.
"""
import hashlib
import json
import os
import shutil
import sys
import tempfile


def sha(b):
    return hashlib.sha256(b).hexdigest()


def resolve_reference(entry, project_dir):
    """Canonical mirror: relative candidates first, hash-gated. Returns
    (path, status) — status one of ok/swapped/missing."""
    for cand_rel in entry["rel_candidates"]:
        cand = os.path.join(project_dir, cand_rel)
        if os.path.exists(cand):
            digest = sha(open(cand, "rb").read())
            if digest == entry["blake3"]:
                return cand, "ok"
            # path exists but wrong content — is the EXPECTED content at the
            # other candidate? then files were swapped
            others = [os.path.join(project_dir, c) for c in entry["rel_candidates"] if c != cand_rel]
            for other in others:
                if os.path.exists(other) and sha(open(other, "rb").read()) == entry["blake3"]:
                    return None, f"swapped: content at {other}, expected at {cand}"
            return None, f"corrupt: hash mismatch at {cand}"
    return None, "missing: no candidate exists"


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()
    proj = os.path.join(tmp, "proj")
    # two dirs, same basename, DIFFERENT content
    for d in ("drums", "keys"):
        os.makedirs(os.path.join(proj, d))
    content_drums = b"drums-audio-" * 100
    content_keys = b"keys-audio--" * 100
    with open(os.path.join(proj, "drums/take.wav"), "wb") as f:
        f.write(content_drums)
    with open(os.path.join(proj, "keys/take.wav"), "wb") as f:
        f.write(content_keys)
    hash_drums = sha(content_drums)
    hash_keys = sha(content_keys)
    assert hash_drums != hash_keys

    entries = [
        {"blake3": hash_drums, "rel_candidates": ["drums/take.wav", "keys/take.wav"]},
        {"blake3": hash_keys, "rel_candidates": ["keys/take.wav", "drums/take.wav"]},
    ]

    # --- normal resolution: both resolve to correct dirs ---
    r1, s1 = resolve_reference(entries[0], proj)
    r2, s2 = resolve_reference(entries[1], proj)
    add("distinct-content-hashes", hash_drums != hash_keys, "same basename, different content")
    add("both-resolve-correctly", s1 == "ok" and s2 == "ok" and "drums" in r1 and "keys" in r2,
        f"{r1} / {r2}")
    rows.append({"normal": [r1, r2]})

    # --- relocation: project moved, relative structure preserved ---
    relocated = os.path.join(tmp, "moved", "proj")
    shutil.copytree(proj, relocated)
    r1m, s1m = resolve_reference(entries[0], relocated)
    r2m, s2m = resolve_reference(entries[1], relocated)
    add("relocation-both-resolve", s1m == "ok" and s2m == "ok",
        "both resolve after relocation — relative candidates portable")
    # hashes re-verified at new location
    add("hashes-reverified-after-relocation",
        sha(open(r1m, "rb").read()) == hash_drums and sha(open(r2m, "rb").read()) == hash_keys,
        "byte-identical content at both relocated paths")

    # --- swapped files: exchange contents between the two dirs ---
    swapped = os.path.join(tmp, "swapped", "proj")
    shutil.copytree(proj, swapped)
    with open(os.path.join(swapped, "drums/take.wav"), "wb") as f:
        f.write(content_keys)  # wrong content in drums dir
    with open(os.path.join(swapped, "keys/take.wav"), "wb") as f:
        f.write(content_drums)
    rs1, ss1 = resolve_reference(entries[0], swapped)
    rs2, ss2 = resolve_reference(entries[1], swapped)
    rows.append({"swapped": [ss1, ss2]})
    add("swap-diagnosed-not-accepted",
        rs1 is None and "swapped" in ss1,
        ss1)
    add("swap-diagnosis-names-both-paths", "keys/take.wav" in ss1 and "drums/take.wav" in ss1,
        f"diagnosis identifies where content actually is: {ss1}")
    add("both-swaps-refused", rs1 is None and rs2 is None,
        "neither reference silently accepts wrong content — never a hash bypass")

    # --- corrupt (not swapped): content destroyed in one place only ---
    corrupt = os.path.join(tmp, "corrupt", "proj")
    shutil.copytree(proj, corrupt)
    with open(os.path.join(corrupt, "drums/take.wav"), "wb") as f:
        f.write(b"destroyed")
    rc, sc = resolve_reference(entries[0], corrupt)
    # drums destroyed but keys still has keys content — not a swap; corrupt
    add("corrupt-vs-swap-distinguished", rc is None and "corrupt" in sc,
        f"corruption diagnosed distinctly from swap: {sc}")

    report = {
        "item": "RE-LINK-61",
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
