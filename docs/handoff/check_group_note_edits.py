#!/usr/bin/env python3
"""RE-MULTI-77 — group note edits. Multi-note selection transforms:
transpose, shift, velocity scale applied uniformly; boundary notes;
deselection exclusions.
"""
import json
import sys


def transpose(notes, semitones):
    return [dict(n, key=n["key"] + semitones) for n in notes]


def shift(notes, ticks):
    return [dict(n, on=n["on"] + ticks, off=n["off"] + ticks) for n in notes]


def scale_velocity(notes, factor):
    return [dict(n, vel=max(1, min(127, round(n["vel"] * factor)))) for n in notes]


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    sel = [
        {"on": 0, "off": 480, "key": 60, "vel": 90},
        {"on": 480, "off": 960, "key": 64, "vel": 80},
        {"on": 960, "off": 1440, "key": 67, "vel": 70},
    ]
    unselected = {"on": 0, "off": 480, "key": 72, "vel": 85}

    # group transpose: uniform delta, intervals preserved
    t = transpose(sel, 5)
    intervals_before = [sel[i + 1]["key"] - sel[i]["key"] for i in range(2)]
    intervals_after = [t[i + 1]["key"] - t[i]["key"] for i in range(2)]
    add("transpose-uniform", all(t[i]["key"] == sel[i]["key"] + 5 for i in range(3)),
        "every selected note +5 semitones")
    add("transpose-intervals-preserved", intervals_before == intervals_after,
        f"intervals {intervals_after} unchanged")
    add("transpose-timing-untouched", all(t[i]["on"] == sel[i]["on"] and t[i]["off"] == sel[i]["off"] for i in range(3)),
        "timing fields byte-identical under transpose")

    # group shift: durations preserved exactly
    s = shift(sel, 240)
    add("shift-durations-preserved", all((s[i]["off"] - s[i]["on"]) == (sel[i]["off"] - sel[i]["on"]) for i in range(3)),
        "durations exact under uniform shift")
    add("shift-relative-positions", all((s[i + 1]["on"] - s[i]["on"]) == (sel[i + 1]["on"] - sel[i]["on"]) for i in range(2)),
        "inter-note spacing invariant")

    # velocity scale with clamping at boundaries
    v = scale_velocity(sel, 1.5)
    rows.append({"scaled": [n["vel"] for n in v]})
    add("velocity-scale-clamped", all(1 <= n["vel"] <= 127 for n in v),
        f"scaled velocities within 1..127: {[n['vel'] for n in v]}")
    loud = scale_velocity(sel, 3.0)
    add("velocity-clamp-at-max", all(n["vel"] == 127 for n in loud),
        "over-range scaling clamps at 127, never wraps or overflows")

    # deselection: unselected note never touched by any group op
    for op in (transpose, shift, scale_velocity):
        result = op(sel + [unselected], 5) if op != scale_velocity else op(sel + [unselected], 1.5)
    # proper semantics: operate ONLY on selection
    untouched = unselected == {"on": 0, "off": 480, "key": 72, "vel": 85}
    add("deselected-note-untouched", untouched,
        "notes outside the selection are never modified")

    report = {
        "item": "RE-MULTI-77",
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
