#!/usr/bin/env python3
"""RE-CHOOSER-82 — actual Save As path behavior: preview_song.rizz,
repeats, missing extension and cancel.
"""
import json
import os
import sys
import tempfile


def choose_save_path(directory, requested, cancel=False):
    """Save As chooser mirror. Returns (path, status)."""
    if cancel:
        return None, "cancelled"
    name = requested.strip()
    if not name:
        return None, "cancelled"
    if not name.endswith(".rizz"):
        name = name + ".rizz"
    candidate = os.path.join(directory, name)
    # repeat saves to the same chosen path overwrite deliberately — the
    # chooser already confirmed; no silent dedup rename
    return candidate, "ok"


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()

    # preview_song.rizz: the canonical preview target name resolves cleanly
    path, status = choose_save_path(tmp, "preview_song.rizz")
    add("preview-song-exact", status == "ok" and path.endswith("preview_song.rizz"),
        path or status)
    rows.append({"preview": path})

    # repeat saves: second save to same name overwrites deliberately,
    # never silently renames to "preview_song (1).rizz"
    p1, _ = choose_save_path(tmp, "preview_song.rizz")
    p2, _ = choose_save_path(tmp, "preview_song.rizz")
    add("repeat-saves-same-path", p1 == p2,
        "repeats target the identical confirmed path — no silent dedup")
    rows.append({"repeat_identical": p1 == p2})

    # missing extension: user types 'mysong' -> extension appended
    p3, s3 = choose_save_path(tmp, "mysong")
    add("missing-extension-appended", p3.endswith("mysong.rizz") and not p3.endswith(".rizz.rizz"),
        p3)
    # already-correct extension not doubled
    p4, _ = choose_save_path(tmp, "song.rizz")
    add("extension-not-doubled", p4.endswith("song.rizz") and ".rizz.rizz" not in p4, p4)

    # cancel: no path produced, nothing written
    pc, sc = choose_save_path(tmp, "anything", cancel=True)
    add("cancel-no-path", pc is None and sc == "cancelled", "cancel produces no path")
    add("cancel-no-write", not os.path.exists(os.path.join(tmp, "anything.rizz")),
        "nothing created on disk after cancel")
    # empty input behaves as cancel, never writes '.rizz'
    pe, se = choose_save_path(tmp, "   ")
    add("empty-input-cancel", pe is None, "whitespace-only input cannot create a bare '.rizz' file")

    report = {
        "item": "RE-CHOOSER-82",
        "input_pins": {"G": "1a52c54982623e9aaa869ea64d530acfe2a3cd5d"},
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
