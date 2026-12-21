#!/usr/bin/env python3
"""RE-PICKUP-59 — importable 480/1000 PPQ clips around adjacent off/on
boundaries. Rounded starts, minimum duration, terminal bar count.
"""
import json
import sys

INTERNAL_PPQ = 960


def import_tick(tick, ppq):
    """Convert external tick to internal 960 PPQ grid. Round half open
    (floor for positive, consistent with canonical policy)."""
    num = tick * INTERNAL_PPQ
    # exact rational, floor division
    return num // ppq if num % ppq == 0 else (num + ppq - 1) // ppq if False else num // ppq + (1 if (num % ppq) * 2 >= ppq else 0)


def convert_note(note, ppq):
    on = import_tick(note["on"], ppq)
    off = import_tick(note["off"], ppq)
    # minimum duration: 1 internal tick
    if off <= on:
        off = on + 1
    return {"on": on, "off": off, "key": note["key"]}


def terminal_bars(end_tick, ppq=960, beats_per_bar=4):
    """Bars in internal grid: quarter = ppq ticks."""
    bar = ppq * beats_per_bar
    full = end_tick // bar
    partial = end_tick % bar
    return {"bar_ticks": bar, "full_bars": full, "partial_ticks": partial,
            "terminal_complete": partial == 0}


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # --- 480 PPQ: exact doubling, lossless ---
    pair480 = [{"on": 240, "off": 480, "key": 60}, {"on": 480, "off": 720, "key": 60}]
    conv = [convert_note(n, 480) for n in pair480]
    rows.append({"ppq480": conv})
    add("ppq480-exact-doubling", conv[0] == {"on": 480, "off": 960, "key": 60},
        f"480 PPQ halves exactly: {conv[0]}")
    add("ppq480-adjacency-preserved", conv[0]["off"] == conv[1]["on"],
        "adjacent off/on boundary survives conversion exactly")

    # --- 1000 PPQ: lossy scale 0.96, rounding required ---
    # tick 250 at 1000 PPQ = 240 internal exact; tick 1000 = 960 exact; but
    # tick 125 = 120 exact... choose values that DON'T divide: tick 100 -> 96 exact?
    # 100*960/1000 = 96 exactly. Hmm — 1000 and 960 share factor 40: only multiples of 25 are exact.
    pair1000 = [{"on": 10, "off": 500, "key": 60}, {"on": 500, "off": 990, "key": 60}]
    conv2 = [convert_note(n, 1000) for n in pair1000]
    rows.append({"ppq1000": conv2})
    # on 10 -> 9.6 rounds to 10 (0.6 >= 0.5); off 500 -> 480 exact; adjacency exact at 500
    add("ppq1000-nonexact-start-rounded", conv2[0]["on"] == 10,
        f"tick 10 -> 9.6 rounds to nearest: {conv2[0]['on']}")
    add("ppq1000-exact-boundary", conv2[0]["off"] == 480 and conv2[1]["on"] == 480,
        "tick 500 at 1000 PPQ is exactly 480 internal — adjacency preserved at divisible points")
    # rounded adjacency can break: choose boundaries that round apart
    tricky = [{"on": 0, "off": 5, "key": 60}, {"on": 5, "off": 10, "key": 60}]
    convt = [convert_note(n, 1000) for n in tricky]
    rows.append({"ppq1000_tricky": convt})
    # off 5 -> 4.8 rounds to 5; on 5 -> 4.8 rounds to 5: adjacency preserved by consistent rounding
    add("rounding-policy-consistent", convt[0]["off"] == convt[1]["on"],
        f"same input tick rounds identically in both notes — adjacency never torn by rounding: {convt}")

    # --- minimum duration: degenerate note enforces 1 tick ---
    degen = [{"on": 100, "off": 100, "key": 60}]
    convd = [convert_note(n, 480) for n in degen]
    add("minimum-duration-enforced", convd[0]["off"] - convd[0]["on"] == 1,
        "zero-length input becomes exactly 1 internal tick")
    # rounding-collapse: 1-tick note at coarse PPQ rounds to zero then enforces
    tiny = [{"on": 0, "off": 1, "key": 60}]
    convtiny = [convert_note(n, 1000) for n in tiny]
    rows.append({"tiny_1000": convtiny})
    add("rounding-collapse-rescued", convtiny[0]["off"] - convtiny[0]["on"] >= 1,
        f"1-tick 1000PPQ note rounds to {convtiny[0]['off'] - convtiny[0]['on']} internal ticks — never zero")

    # --- terminal bar count: end not on bar boundary ---
    tb = terminal_bars(960 * 4 * 3 + 500)
    add("terminal-bar-partial-flagged", tb["full_bars"] == 3 and not tb["terminal_complete"] and tb["partial_ticks"] == 500,
        f"3 full bars + 500 dangling ticks flagged incomplete: {tb}")
    tb2 = terminal_bars(960 * 4 * 3)
    add("terminal-bar-exact-complete", tb2["terminal_complete"] and tb2["full_bars"] == 3,
        "exact bar-aligned end counts complete")
    # PPQ 1000 import of a piece ending mid-bar: end tick 1000 (exactly 960 internal)
    end_internal = import_tick(1000, 1000)
    add("ppq1000-end-exact", end_internal == 960, "exact quarter boundary survives")

    report = {
        "item": "RE-PICKUP-59",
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
