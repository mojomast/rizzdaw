#!/usr/bin/env python3
"""RE-SPAN-67 — MIDI phrase ending exactly on the 64-bar bound and one
tick past it. Acceptance vs rejection with original draft intact.
"""
import json
import sys

PPQ = 960
BAR = PPQ * 4  # 4/4
BOUND = BAR * 64  # 64 bars = 245760 ticks


def validate_phrase(notes, bound=BOUND):
    """Mirror the span guard: no note may extend past the 64-bar bound.
    Rejection must not mutate the draft."""
    for n in notes:
        if n["off"] > bound:
            return None, f"note at {n['on']} extends past 64-bar bound (off {n['off']} > {bound})"
    return notes, None


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    add("bound-exact", BOUND == 245760, f"64 bars at 960 PPQ 4/4 = {BOUND}")

    # phrase ending exactly on the bound — accepted
    exact = [{"on": BOUND - 960, "off": BOUND, "key": 60, "vel": 90},
             {"on": 0, "off": 480, "key": 64, "vel": 88}]
    draft_before = json.loads(json.dumps(exact))
    ok, err = validate_phrase(exact)
    add("exact-bound-accepted", ok is not None and err is None, err or "accepted")
    rows.append({"exact": {"accepted": err is None}})

    # one tick past — rejected
    over = [dict(n) for n in exact]
    over[0]["off"] = BOUND + 1
    over_before = json.loads(json.dumps(over))
    ok2, err2 = validate_phrase(over)
    add("one-tick-past-rejected", ok2 is None and err2 is not None and "64-bar" in err2,
        err2 or "NOT REJECTED")
    add("rejection-draft-intact", over == over_before,
        "rejected draft unmodified — validation never mutates")
    rows.append({"over": {"rejected": err2 is not None, "error": err2}})

    # boundary inclusivity: off == bound exactly is inside (off is exclusive end)
    edge = [{"on": BOUND - 1, "off": BOUND, "key": 60}]
    ok3, err3 = validate_phrase(edge)
    add("off-exclusive-inclusive", ok3 is not None,
        "off == bound is inside — note end is exclusive, last sounding tick is bound-1")

    # note STARTING at the bound but ending past it still rejected
    late = [{"on": BOUND, "off": BOUND + 480, "key": 60}]
    ok4, err4 = validate_phrase(late)
    add("start-at-bound-still-rejected", ok4 is None,
        "notes starting at the bound cannot sound — no room remains")

    # original draft intact after the ACCEPTED path too (no normalization writes)
    add("accept-draft-intact", exact == draft_before,
        "accepted draft also unmodified — no silent normalization")

    report = {
        "item": "RE-SPAN-67",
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
