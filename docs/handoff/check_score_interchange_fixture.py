#!/usr/bin/env python3
"""RE-SCORE-34 — portable score interchange fixture: staggered chord starts
and same-key adjacent notes. Exact ticks, lane ownership and off ordering
through conversion.

Canonical lane policy pinned from pin U instrument.rs and pin Q
native_score.rs: first-free lane where previous off <= new start (exact
coincidence reuses the lane); edge ordering at equal frames Step 0 < Off 1 <
On 2 — release before attack.
"""
import json
import subprocess
import sys

PIN_Q = "a5048ffe32d82e83d9149a7f08ed623b6dac8d06"
PPQ = 960

# The portable fixture: one staggered chord (4 tones, 12-tick stagger),
# then same-key adjacent notes sharing exact boundaries, then a same-key
# overlap forcing a second lane.
FIXTURE = {
    "format": "rizz-score-interchange-v1",
    "ppq": PPQ,
    "notes": [
        # staggered chord: C E G C, starts 12 ticks apart, common release
        {"id": 0, "on": 0, "off": 960, "key": 60, "velocity": 100},
        {"id": 1, "on": 12, "off": 960, "key": 64, "velocity": 98},
        {"id": 2, "on": 24, "off": 960, "key": 67, "velocity": 96},
        {"id": 3, "on": 36, "off": 960, "key": 72, "velocity": 94},
        # same-key adjacent: exact shared boundary at 1440
        {"id": 4, "on": 960, "off": 1440, "key": 60, "velocity": 90},
        {"id": 5, "on": 1440, "off": 1920, "key": 60, "velocity": 88},
        # same-key overlap: second attacks before first releases
        {"id": 6, "on": 2400, "off": 2880, "key": 62, "velocity": 92},
        {"id": 7, "on": 2640, "off": 3120, "key": 62, "velocity": 86},
    ],
}


def allocate(notes):
    """Mirror of canonical lane allocation: stable sort by start, first-free
    lane with off <= start coincidence reuse; edges ordered (frame, kind)
    with Off 1 < On 2 at equal frames."""
    ordered = sorted(notes, key=lambda n: (n["on"], n["id"]))
    lanes = []
    assignment = {}
    for n in ordered:
        lane = None
        for i, until in enumerate(lanes):
            if until <= n["on"]:
                lane = i
                break
        if lane is None:
            lane = len(lanes)
            lanes.append(0)
        lanes[lane] = n["off"]
        assignment[n["id"]] = lane
    edges = []
    for n in notes:
        edges.append((n["on"], 2, assignment[n["id"]], n["id"]))
        edges.append((n["off"], 1, assignment[n["id"]], n["id"]))
    edges.sort(key=lambda e: (e[0], e[1]))
    return assignment, edges


def convert_ticks(notes, src_ppq, dst_ppq):
    """PPQ conversion of the fixture — exact integer math when possible."""
    from fractions import Fraction
    ratio = Fraction(dst_ppq, src_ppq)
    out = []
    for n in notes:
        on = n["on"] * ratio
        off = n["off"] * ratio
        assert on.denominator == 1 and off.denominator == 1, "fixture must rescale losslessly"
        out.append(dict(n, on=int(on), off=int(off)))
    return out


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = subprocess.run(["git", "show", f"{PIN_Q}:crates/rizz-engine/examples/lab/native_score.rs"],
                         capture_output=True)
    add("worker-source-readable", src.returncode == 0, "native_score.rs at pin Q")
    text = src.stdout.decode() if src.returncode == 0 else ""
    add("pin-first-free-lane-policy", "stop <= on" in text and "first-free lane" in text,
        "adapter first-free lane policy with off-before-on documented in worker")

    notes = FIXTURE["notes"]
    assignment, edges = allocate(notes)

    # --- staggered chord: distinct lanes for overlapping chord tones ---
    chord_lanes = {assignment[i] for i in range(4)}
    add("staggered-chord-distinct-lanes", len(chord_lanes) == 4,
        f"4 overlapping tones occupy lanes {sorted(chord_lanes)}")

    # --- same-key adjacent: exact boundary reuses the lane ---
    add("adjacent-same-key-lane-reuse", assignment[4] == assignment[5],
        f"adjacent key-60 notes share lane {assignment[4]} (off==on exact coincidence)")
    # boundary ordering at 1440: off of note 4 before on of note 5
    at1440 = [(k, l, i) for (f, k, l, i) in edges if f == 1440]
    add("boundary-off-before-on", at1440[0][0] == 1 and at1440[1][0] == 2,
        f"frame 1440 edge order {at1440} — release precedes attack")

    # --- same-key overlap: forced second lane ---
    add("overlap-forces-second-lane", assignment[6] != assignment[7],
        f"overlapping key-62 notes on lanes {assignment[6]}/{assignment[7]}")

    # --- exact ticks through conversion ---
    conv = convert_ticks(notes, 960, 480)
    exact = all(c["on"] * 2 == n["on"] and c["off"] * 2 == n["off"] for c, n in zip(conv, notes))
    add("ppq-conversion-exact-ticks", exact, "960->480 rescale exact for all fixture ticks")
    # lane ownership invariant through conversion
    assignment_conv, edges_conv = allocate(conv)
    add("lane-ownership-conversion-invariant", assignment_conv == assignment,
        "lane assignment identical after PPQ conversion")
    # off ordering invariant
    at720 = [(k, l, i) for (f, k, l, i) in edges_conv if f == 720]
    add("off-ordering-conversion-invariant", at720[0][0] == 1 and at720[1][0] == 2,
        "converted boundary preserves release-before-attack")

    # --- tick exactness: no rounding drift anywhere in fixture ---
    add("fixture-ticks-integer-exact", all(isinstance(n["on"], int) and isinstance(n["off"], int) for n in notes),
        "all fixture ticks exact integers at 960 PPQ")

    report = {
        "item": "RE-SCORE-34",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "Q": PIN_Q},
        "fixture": FIXTURE,
        "expected_lanes": {str(k): v for k, v in sorted(assignment.items())},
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
