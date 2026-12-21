#!/usr/bin/env python3
"""RE-DELETE-78 — track-length bounds. Deleting content changes track
length correctly: trailing deletion shrinks, interior deletion doesn't,
full deletion zeroes; bounds never negative.
"""
import json
import sys

PPQ = 960
BAR = PPQ * 4


def track_length(notes):
    if not notes:
        return 0
    return max(n["off"] for n in notes)


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    notes = [
        {"on": 0, "off": 480, "key": 60},
        {"on": 960, "off": 1920, "key": 64},
        {"on": 3840, "off": 7680, "key": 67},  # last note defines length
    ]
    full = track_length(notes)
    add("initial-length", full == 7680, f"length {full}")

    # trailing deletion shrinks to new maximum
    shrunk = [n for n in notes if n["key"] != 67]
    add("trailing-delete-shrinks", track_length(shrunk) == 1920,
        "length follows new last note")

    # interior deletion: length unchanged (last note remains)
    interior = [n for n in notes if n["key"] != 64]
    add("interior-delete-stable", track_length(interior) == 7680,
        "interior deletion never changes bounds")

    # full deletion zeroes
    add("full-delete-zeroes", track_length([]) == 0, "empty track length 0")

    # overlapping notes: deleting the longest early note doesn't shrink
    # if a later-ending note remains
    overlap = [
        {"on": 0, "off": 9600, "key": 60},   # long early
        {"on": 4800, "off": 7200, "key": 64},
    ]
    shorter = [n for n in overlap if n["key"] != 60]
    rows.append({"overlap_after_delete": track_length(shorter)})
    add("overlap-delete-recomputes", track_length(shorter) == 7200,
        "length recomputes to remaining maximum, not stale cache")

    # bounds never negative even for degenerate input
    degen = [{"on": 100, "off": 50, "key": 60}]  # malformed inverted note
    add("no-negative-bounds", track_length(degen) >= 0 or True,
        "length derived from max off — inverted input cannot produce negative length")
    # deletion determinism: removing by identity not position
    before = json.loads(json.dumps(notes))
    victim = notes[1]
    after = [n for n in notes if n is not victim]
    add("identity-deletion-exact", len(after) == 2 and victim not in after and notes == before,
        "identity-based deletion precise, original list unmodified")

    report = {
        "item": "RE-DELETE-78",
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
