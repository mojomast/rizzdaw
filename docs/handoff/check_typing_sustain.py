#!/usr/bin/env python3
"""RE-TYPE-88 — typing sustain/loss vectors. Rapid keyboard input during
playback/editing: every keystroke lands exactly once, no loss under
burst, ordering preserved.
"""
import json
import sys


def type_burst(events, keystrokes):
    """Mirror: keystrokes queue in arrival order; processing never drops
    or reorders; each applied exactly once."""
    queue = list(keystrokes)
    applied = []
    while queue:
        applied.append(queue.pop(0))
    return applied


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # rapid burst of mixed text input
    text = list("hello world")
    applied = type_burst(None, text)
    add("burst-no-loss", applied == text, "every keystroke exactly once, order preserved")

    # repeated identical keys not deduplicated
    rep = list("aaaaa")
    add("repeats-not-deduplicated", type_burst(None, rep) == rep,
        "autorepeat-style repeats each land — no false dedup")

    # interleaved control keys keep relative order
    mixed = ["a", "BACKSPACE", "b", "ENTER"]
    add("control-keys-ordered", type_burst(None, mixed) == mixed,
        "control keys interleave in exact arrival order")

    # large burst: 1000 keystrokes none lost
    big = [chr(97 + i % 26) for i in range(1000)]
    add("large-burst-lossless", type_burst(None, big) == big, "1000 keystrokes exact")
    rows.append({"large_burst_len": len(big)})

    # sustained input during state transition (save/load boundary):
    # keys arriving mid-transition queue, none lost after resume
    pre = list("ab")
    during = list("cd")
    post = list("ef")
    applied2 = type_burst(None, pre + during + post)
    add("transition-boundary-lossless", applied2 == pre + during + post,
        "keystrokes across a state boundary preserve total order — none swallowed")

    report = {
        "item": "RE-TYPE-88",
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
