#!/usr/bin/env python3
"""RE-ROLL-53 — adjacent/same-key piano-roll notes through supported
interchange: off-before-on, lane identity, split and merge boundaries.
Provides actual importable data (MIDI file bytes + score JSON).
"""
import json
import struct
import sys
from pathlib import Path

PPQ = 960


def allocate(notes):
    """Canonical lane allocation: stable sort, first-free with off<=on reuse."""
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
    return assignment


def split_note(note, at):
    """Split at an interior tick: two notes sharing the boundary exactly."""
    assert note["on"] < at < note["off"], "split must be interior"
    return [
        dict(note, id=note["id"] * 2 + 1, off=at),
        dict(note, id=note["id"] * 2 + 2, on=at),
    ]


def merge_notes(a, b):
    """Merge exactly-adjacent same-key notes."""
    assert a["key"] == b["key"] and a["off"] == b["on"], "merge requires same key, exact adjacency"
    return {"id": a["id"], "on": a["on"], "off": b["off"], "key": a["key"], "vel": a["vel"]}


def vlq(n):
    out = [n & 0x7F]
    n >>= 7
    while n:
        out.insert(0, (n & 0x7F) | 0x80)
        n >>= 7
    return bytes(out)


def export_midi(notes):
    """Actual importable SMF type-0 bytes with off-before-on ordering."""
    events = []
    for n in notes:
        events.append((n["on"], 1, bytes([0x90, n["key"], n["vel"]])))
        events.append((n["off"], 0, bytes([0x80, n["key"], 0])))
    events.sort(key=lambda e: (e[0], e[1]))
    data = bytearray()
    prev = 0
    for tick, _, payload in events:
        data += vlq(tick - prev) + payload
        prev = tick
    data += b'\x00\xff\x2f\x00'
    return b'MThd' + struct.pack('>IHHH', 6, 0, 1, PPQ) + b'MTrk' + struct.pack('>I', len(data)) + bytes(data)


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # --- base fixture: same-key adjacent pair ---
    base = [
        {"id": 0, "on": 0, "off": 480, "key": 60, "vel": 90},
        {"id": 1, "on": 480, "off": 960, "key": 60, "vel": 88},
        {"id": 2, "on": 0, "off": 960, "key": 64, "vel": 80},
    ]
    a = allocate(base)
    add("adjacent-share-lane", a[0] == a[1], f"exact-adjacent same-key notes share lane {a[0]}")
    add("overlap-separate-lane", a[2] != a[0], "overlapping key-64 on its own lane")

    # --- split at interior boundary: resulting adjacency inherits lane reuse ---
    long_note = {"id": 10, "on": 960, "off": 1920, "key": 67, "vel": 95}
    halves = split_note(long_note, 1440)
    add("split-exact-boundary", halves[0]["off"] == 1440 and halves[1]["on"] == 1440,
        "split halves share the exact split tick")
    add("split-preserves-extent", halves[0]["on"] == 960 and halves[1]["off"] == 1920,
        "no tick loss or gain at the outer edges")
    lanes_split = allocate(halves)
    add("split-halves-share-lane", lanes_split[halves[0]["id"]] == lanes_split[halves[1]["id"]],
        "split halves reuse one lane through exact adjacency — split is lane-neutral")

    # --- split at boundary endpoints is rejected (non-interior) ---
    for bad in (960, 1920):
        try:
            split_note(long_note, bad)
            ok = False
        except AssertionError:
            ok = True
        if not ok:
            break
    else:
        ok = True
    add("split-endpoint-rejected", ok, "splitting exactly at on or off rejected — degenerate zero-length half")

    # --- merge inverse: exact-adjacent same-key halves rejoin losslessly ---
    merged = merge_notes(halves[0], halves[1])
    add("merge-restores-original", merged["on"] == 960 and merged["off"] == 1920 and merged["key"] == 67,
        "merge of exact-adjacent halves restores the original extent")
    # merge mismatched keys rejected
    try:
        merge_notes(halves[0], dict(halves[1], key=68))
        mok = False
    except AssertionError:
        mok = True
    add("merge-mismatched-key-rejected", mok, "different keys cannot merge")
    # merge with a gap rejected
    try:
        merge_notes(halves[0], dict(halves[1], on=1450))
        mok2 = False
    except AssertionError:
        mok2 = True
    add("merge-gap-rejected", mok2, "gap between notes prevents merge — exact adjacency required")

    # --- actual importable data: MIDI export of the fixture ---
    midi = export_midi(base)
    Path("/tmp/re53-fixture.mid").write_bytes(midi)
    add("importable-midi-written", midi[:4] == b'MThd' and len(midi) > 40,
        f"/tmp/re53-fixture.mid — {len(midi)} bytes, division {PPQ}")
    # off-before-on at the shared 480 boundary inside the byte stream:
    # locate the off event (0x80 60) before the on event (0x90 60) after it
    idx_off = midi.find(bytes([0x80, 60, 0]))
    idx_on = midi.find(bytes([0x90, 60, 88]))
    add("byte-level-off-before-on", 0 < idx_off < idx_on,
        f"off at byte {idx_off} precedes on at byte {idx_on}")

    rows.append({"fixture": base, "lanes": {str(k): v for k, v in sorted(a.items())}})
    report = {
        "item": "RE-ROLL-53",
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
