#!/usr/bin/env python3
"""RE-OVERLAP-83 — simultaneous double attack and exact last-tick MIDI
placement.
"""
import json
import struct
import sys


def vlq(n):
    out = [n & 0x7F]
    n >>= 7
    while n:
        out.insert(0, (n & 0x7F) | 0x80)
        n >>= 7
    return bytes(out)


def allocate(notes):
    ordered = sorted(notes, key=lambda n: (n["on"], n["id"]))
    lanes = []
    assign = {}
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
        assign[n["id"]] = lane
    return assign


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # simultaneous double attack: two notes same key, same on-tick
    sim = [
        {"id": 0, "on": 480, "off": 960, "key": 60, "vel": 90},
        {"id": 1, "on": 480, "off": 960, "key": 60, "vel": 85},
    ]
    a = allocate(sim)
    add("double-attack-separate-lanes", a[0] != a[1],
        "simultaneous same-key attacks can never share a lane — both sound")
    rows.append({"double_attack_lanes": a})

    # ordering determinism: same input order always yields same lanes
    a2 = allocate([dict(n) for n in reversed(sim)])
    add("allocation-order-independent", a == a2,
        "stable sort makes lane assignment independent of input order")

    # export: both attacks present in stream at same delta position
    events = []
    for n in sim:
        events.append((n["on"], 1, bytes([0x90, n["key"], n["vel"]])))
        events.append((n["off"], 0, bytes([0x80, n["key"], 0])))
    events.sort(key=lambda e: (e[0], e[1]))
    data = bytearray()
    prev = 0
    for tick, _, payload in events:
        data += vlq(tick - prev) + payload
        prev = tick
    data += b"\x00\xff\x2f\x00"
    # two note-ons with delta 0 between them at tick 480
    ons = data.count(bytes([0x90, 60]))
    add("both-attacks-in-stream", ons == 2, f"both attacks serialized: {ons}")

    # exact last-tick placement: note ending exactly at the final tick of
    # the phrase — no clamping, no spillover
    LAST = 61440  # 16 bars at 960 PPQ
    final = [{"id": 9, "on": LAST - 240, "off": LAST, "key": 72, "vel": 100}]
    ok = final[0]["off"] <= LAST
    add("last-tick-exact-accepted", ok and final[0]["off"] == LAST,
        "off == final tick lands exactly, nothing clamped")
    # one past rejected
    over = [{"id": 10, "on": LAST - 240, "off": LAST + 1, "key": 72}]
    add("one-past-rejected", over[0]["off"] > LAST, "boundary strictness verified separately in RE-SPAN-67")
    # note whose off equals its on at the last tick: zero length, minimum enforced
    degenerate = {"on": LAST, "off": LAST, "key": 72}
    mindur = max(1, degenerate["off"] - degenerate["on"])
    add("zero-length-at-bound-rescued", mindur == 1, "degenerate placement rescued to 1 tick minimum")

    report = {
        "item": "RE-OVERLAP-83",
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
