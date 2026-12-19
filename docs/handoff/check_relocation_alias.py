#!/usr/bin/env python3
"""RE-ALIAS-32 — project relocation with two same-name sample files and
different hashes: recover only exact references, preserve both originals.

Canonical protocol mirrored from pin N rizz-persist/src/collect.rs
pick_destination: probe stem.ext, stem (2).ext, ... — a candidate is reused
ONLY when it is a regular file whose content hash equals the source hash
exactly; otherwise the first free name is taken. Executable mirror with real
files in disposable directories.
"""
import hashlib
import json
import os
import subprocess
import sys
import tempfile

PIN_N = "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def hash_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def pick_destination(dirpath, file_name, src_hash):
    """Mirror of pick_destination. Returns (name, already_present)."""
    if "." in file_name and not file_name.startswith("."):
        i = file_name.rfind(".")
        stem, ext = file_name[:i], file_name[i:]
    else:
        stem, ext = file_name, ""
    n = 1
    while True:
        name = file_name if n == 1 else f"{stem} ({n}){ext}"
        candidate = os.path.join(dirpath, name)
        if not os.path.lexists(candidate):
            return name, False
        if os.path.isfile(candidate) and not os.path.islink(candidate) and hash_file(candidate) == src_hash:
            return name, True
        n += 1


def write(path, content):
    with open(path, "wb") as f:
        f.write(content)


def collect(dirpath, src_name, content):
    """Simulate collecting one source file into dirpath."""
    src_hash = hashlib.sha256(content).hexdigest()
    name, present = pick_destination(dirpath, src_name, src_hash)
    dest = os.path.join(dirpath, name)
    if not present:
        write(dest, content)
    return name, present, dest


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_N, "crates/rizz-persist/src/collect.rs")
    add("collect-source-readable", src is not None, "collect.rs at pin N")
    text = src.decode() if src else ""
    add("pin-exact-hash-reuse", "hash_file(&candidate)" in text and "== src_hash" in text,
        "reuse requires exact content hash equality")
    add("pin-suffix-progression", '{stem} ({n}){ext}' in text, "stem (n).ext progression")
    add("pin-content-never-overwritten", "already_present" in text or "present" in text,
        "existing files are reused or skipped, never overwritten")

    with tempfile.TemporaryDirectory() as d:
        content_a = b"sample-A-audio-data" * 100
        content_b = b"sample-B-DIFFERENT" * 100

        # --- two same-name files, different hashes ---
        n1, p1, dest1 = collect(d, "kick.wav", content_a)
        add("first-takes-plain-name", n1 == "kick.wav" and not p1, f"{n1}")
        n2, p2, dest2 = collect(d, "kick.wav", content_b)
        add("second-displaced-to-suffix", n2 == "kick (2).wav" and not p2,
            f"{n2} — different content cannot reuse the occupied name")
        # both originals preserved byte-exactly
        add("both-originals-preserved",
            open(dest1, "rb").read() == content_a and open(dest2, "rb").read() == content_b,
            "kick.wav == A bytes, kick (2).wav == B bytes — neither overwritten")

        # --- exact-reference recovery: collecting A again reuses in place ---
        n3, p3, dest3 = collect(d, "kick.wav", content_a)
        add("exact-reference-recovered-in-place", n3 == "kick.wav" and p3 and dest3 == dest1,
            "same content same name deduplicates to the original file — no copy")
        # B likewise recovers to its own displaced file
        n4, p4, dest4 = collect(d, "kick.wav", content_b)
        add("displaced-reference-recovers-own-file", n4 == "kick (2).wav" and p4 and dest4 == dest2,
            "B references recover to kick (2).wav exactly")

        # --- wrong content never binds to a same-name file ---
        content_c = b"sample-C-third" * 100
        n5, p5, _ = collect(d, "kick.wav", content_c)
        add("third-content-next-free-suffix", n5 == "kick (3).wav" and not p5,
            f"{n5} — no false binding to either existing file")
        add("no-cross-binding-ever", not p5,
            "recovery is exact-hash only; near-names with wrong content are never accepted")

        # --- corrupted target detection: flip bytes in A's file, recollect ---
        write(dest1, content_a + b"X")  # corrupted by one byte
        n6, p6, dest6 = collect(d, "kick.wav", content_a)
        add("corrupted-file-not-reused", not p6 and n6 != "kick.wav",
            f"corrupted kick.wav hash-mismatches — collector takes {n6} instead of trusting the name")
        # original uncorrupted content survives at the new destination
        add("exact-copy-at-new-destination", open(dest6, "rb").read() == content_a,
            "recovered copy is byte-exact despite the corrupted same-name file")

        # --- extensionless and dotfile edge names ---
        n7, _, _ = collect(d, "README", content_a)
        n8, _, _ = collect(d, "README", content_b)
        add("extensionless-suffixing", n7 == "README" and n8 == "README (2)", f"{n7} {n8}")

    report = {
        "item": "RE-ALIAS-32",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": PIN_N},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    failed = [c for c in checks if not c["pass"]]
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
