#!/usr/bin/env python3
"""RE-BOUNDS-84 — hidden longer sibling vs explicit automation/loop
bounds. Content extending beyond the visible loop must not silently
extend playback bounds; explicit bounds win.
"""
import json
import sys


def effective_bounds(notes_end, automation_end, loop_end):
    """Canonical mirror: playback/loop bounds are EXPLICIT. Hidden content
    beyond the loop is preserved in the document but never extends the
    effective bounds."""
    return {
        "effective_end": loop_end,
        "content_end": max(notes_end, automation_end),
        "hidden": max(notes_end, automation_end) > loop_end,
    }


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # sibling track has content out to bar 20, but loop ends at bar 16
    BAR = 3840
    loop_end = 16 * BAR
    notes_end = 20 * BAR       # hidden longer sibling
    automation_end = 14 * BAR  # inside the loop

    b = effective_bounds(notes_end, automation_end, loop_end)
    rows.append({"case_hidden": b})
    add("explicit-loop-wins", b["effective_end"] == loop_end,
        "loop bound exactly 16 bars despite content at 20")
    add("hidden-sibling-flagged", b["hidden"] is True,
        "hidden content detected and exposed, never silently played")
    add("content-preserved-not-trimmed", b["content_end"] == notes_end,
        "document keeps the hidden sibling — bounds are playback scope, not destructive trim")

    # automation beyond loop: same rule
    b2 = effective_bounds(10 * BAR, 18 * BAR, loop_end)
    add("automation-beyond-loop-bounded", b2["effective_end"] == loop_end and b2["hidden"],
        "automation past the loop is hidden the same way")

    # everything inside: no hidden flag
    b3 = effective_bounds(12 * BAR, 14 * BAR, loop_end)
    add("no-hidden-when-inside", b3["hidden"] is False and b3["effective_end"] == loop_end,
        "clean case flagged clean")

    # loop moved wider: previously hidden content becomes audible
    b4 = effective_bounds(notes_end, automation_end, 24 * BAR)
    add("widening-reveals", b4["hidden"] is False and b4["effective_end"] == 24 * BAR,
        "extending the loop reveals the sibling without any content edit")

    report = {
        "item": "RE-BOUNDS-84",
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
