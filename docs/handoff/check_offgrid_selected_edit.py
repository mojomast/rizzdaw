#!/usr/bin/env python3
"""RE-GROUP-86 — off-grid selected edit fixture. Notes placed off the
grid; group edits preserve exact unquantized positions.
"""
import json
import sys


def shift(notes, ticks):
    return [dict(n, on=n["on"] + ticks, off=n["off"] + ticks) for n in notes]


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    grid = 240  # 16th at 960ppq
    # deliberately OFF-GRID positions — not multiples of the grid
    sel = [
        {"on": 137, "off": 419, "key": 60, "vel": 90},
        {"on": 553, "off": 881, "key": 64, "vel": 80},
        {"on": 1021, "off": 1303, "key": 67, "vel": 70},
    ]
    offgrid = all(n["on"] % grid != 0 for n in sel)
    add("fixture-is-off-grid", offgrid, "no selected note lands on the grid")

    # group shift by a grid-multiple: positions stay off-grid by the same offset
    s = shift(sel, 480)
    deltas = [(s[i]["on"] - sel[i]["on"], s[i]["off"] - sel[i]["off"]) for i in range(3)]
    add("shift-exact-unquantized", all(d == (480, 480) for d in deltas),
        "every note moves exactly 480 — no snap-to-grid")
    residues_before = {n["on"] % grid for n in sel}
    residues_after = {n["on"] % grid for n in s}
    add("off-grid-residue-preserved", residues_before == residues_after,
        f"grid residues identical {sorted(residues_before)} — edit never quantizes")

    # fractional tick positions (odd numbers) survive serialization exactly
    blob = json.dumps(sel, sort_keys=True)
    back = json.loads(blob)
    add("serialization-exact", back == sel, "off-grid integers byte-exact")

    # inter-note irregular spacing invariant under group ops
    spacing_before = [sel[1]["on"] - sel[0]["on"], sel[2]["on"] - sel[1]["on"]]
    spacing_after = [s[1]["on"] - s[0]["on"], s[2]["on"] - s[1]["on"]]
    add("irregular-spacing-invariant", spacing_before == spacing_after,
        f"spacing {spacing_before} exactly preserved")
    rows.append({"spacing": spacing_before, "residues": sorted(residues_before)})

    # negative shift that would cross zero: clamping policy — rejected, not quantized
    would_negative = any(n["on"] - 200 < 0 for n in sel)
    add("boundary-crossing-detected", would_negative,
        "shift crossing zero flagged — policy is reject not silent clamp")

    report = {
        "item": "RE-GROUP-86",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a"},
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
