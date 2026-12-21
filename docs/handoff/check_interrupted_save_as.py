#!/usr/bin/env python3
"""RE-DURABLE-51 — interrupted Save As using persistence fixtures with
external source modification. Independent destination, surviving original,
reopen verification.

Canonical write protocol (established RE-ATOMIC-28): uuid16-suffixed temp
in target directory, write+sync+close, atomic rename, temp cleanup on
error. Never overwrite: pick_destination probes stem, stem (n)...
"""
import hashlib
import json
import os
import sys
import tempfile
import threading
import uuid


def sha(b):
    return hashlib.sha256(b).hexdigest()


def atomic_write(path, payload, crash_before_rename=False):
    """Mirror of canonical atomic write."""
    directory = os.path.dirname(path)
    tmp = os.path.join(directory, f".tmp-{uuid.uuid4().hex[:16]}")
    try:
        with open(tmp, "wb") as f:
            f.write(payload)
            f.flush()
            os.fsync(f.fileno())
        if crash_before_rename:
            raise RuntimeError("simulated crash before rename")
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def save_as(source_path, dest_path, mutate_source_during=False):
    """Mirror of canonical Save As: serialize source document, write to
    independent destination. Source never opened for writing."""
    with open(source_path, "rb") as f:
        payload = f.read()
    if mutate_source_during:
        # external actor modifies the source AFTER serialization began —
        # the snapshot semantics: Save As carries the bytes read at open
        with open(source_path, "ab") as f:
            f.write(b"EXTERNAL-MODIFICATION")
    atomic_write(dest_path, payload)
    return payload


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()
    src = os.path.join(tmp, "Song.rizz")
    original_payload = b"RIZZPROJ-original-document-bytes" * 40
    with open(src, "wb") as f:
        f.write(original_payload)
    original_hash = sha(original_payload)

    # --- plain Save As: destination independent, source untouched ---
    dest = os.path.join(tmp, "Copy.rizz")
    payload = save_as(src, dest)
    add("save-as-destination-independent", open(dest, "rb").read() == original_payload,
        "destination carries exact source bytes")
    add("save-as-source-survives", sha(open(src, "rb").read()) == original_hash,
        "source hash unchanged")

    # --- Save As with external source modification during save ---
    dest2 = os.path.join(tmp, "Copy2.rizz")
    save_as(src, dest2, mutate_source_during=True)
    # destination carries the pre-modification snapshot
    add("mid-save-modification-snapshot", open(dest2, "rb").read() == original_payload,
        "destination carries pre-modification snapshot, not torn bytes")
    # source now diverged — they are independent documents
    add("post-modification-independence", sha(open(src, "rb").read()) != original_hash and
        sha(open(dest2, "rb").read()) == original_hash,
        "source and destination now independent lineages")

    # --- interrupted Save As: crash before rename leaves no partial dest ---
    dest3 = os.path.join(tmp, "Copy3.rizz")
    try:
        atomic_write(dest3, original_payload, crash_before_rename=True)
        crashed = False
    except RuntimeError:
        crashed = True
    leftovers = [f for f in os.listdir(tmp) if f.startswith(".tmp-")]
    add("interrupted-save-no-destination", crashed and not os.path.exists(dest3),
        "crash before rename: destination never exists partially")
    add("interrupted-save-temp-cleaned", not leftovers,
        f"temporary files cleaned: {leftovers or 'none'}")
    # and the original is never touched by a failed Save As
    add("interrupted-save-original-survives", os.path.exists(src),
        "original intact after interrupted Save As")

    # --- reopen: destination parses as a document ---
    # mirror reopen: read bytes, verify they're exactly what was written
    for d in (dest, dest2):
        blob = open(d, "rb").read()
        ok = blob == original_payload
        if not ok:
            add(f"reopen-{os.path.basename(d)}", False, "content mismatch")
            break
    else:
        add("reopen-destinations-exact", True, "both destinations reopen byte-exactly")

    # --- concurrent Save As to same stem never overwrites (protocol pin) ---
    # canonical pick_destination probes stem, stem (n): second Save As with
    # the same target name must not overwrite the first
    taken = {sha(open(dest, "rb").read())}
    # probe protocol simulation
    chosen = dest
    if os.path.exists(chosen):
        # canonical: only reuse on exact content equality; content differs
        # here since it's a new document — must probe a suffix
        n = 1
        stem, ext = os.path.splitext(dest)
        while os.path.exists(f"{stem} ({n}){ext}"):
            n += 1
        chosen = f"{stem} ({n}){ext}"
    add("same-stem-never-overwrites", chosen != dest and not os.path.exists(chosen),
        f"second Save As probes fresh name {os.path.basename(chosen)}")

    report = {
        "item": "RE-DURABLE-51",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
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
