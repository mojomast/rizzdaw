#!/usr/bin/env python3
"""RE-ORDER-68 — overlapping same-key notes across tracks/channels through
import/export. Duration pairing and deterministic ordering at equal times.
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


def export_track(notes, channel):
    events = []
    for n in notes:
        events.append((n["on"], 1, bytes([0x90 | channel, n["key"], n["vel"]])))
        events.append((n["off"], 0, bytes([0x80 | channel, n["key"], 0])))
    # deterministic ordering: tick then off-before-on then stable by key
    events.sort(key=lambda e: (e[0], e[1], e[2][1]))
    data = bytearray()
    prev = 0
    for tick, _, payload in events:
        data += vlq(tick - prev) + payload
        prev = tick
    data += b'\x00\xff\x2f\x00'
    return b'MTrk' + struct.pack('>I', len(data)) + bytes(data)


def pair_notes(events):
    """Import pairing: per (channel,key) FIFO stack."""
    active = {}
    out = []
    for tick, status, ch, d in events:
        kb = status & 0xF0
        key = (ch, d[0])
        if kb == 0x90 and d[1] > 0:
            active.setdefault(key, []).append((tick, d[1]))
        elif kb in (0x80, 0x90):
            if active.get(key):
                on, vel = active[key].pop(0)
                out.append({"channel": ch, "key": d[0], "on": on, "off": tick, "vel": vel})
    return sorted(out, key=lambda n: (n["on"], n["channel"], n["key"]))


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # overlapping same-key on two channels: durations differ
    # ch0: 0..960 key60; ch1: 480..1440 key60 — overlap window 480..960
    events = [
        (0, 0x90, 0, [60, 90]),
        (480, 0x90, 1, [60, 85]),
        (960, 0x80, 0, [60, 0]),
        (1440, 0x80, 1, [60, 0]),
    ]
    paired = pair_notes(events)
    rows.append({"paired": paired})
    add("per-channel-pairing", len(paired) == 2 and
        any(p["channel"] == 0 and p["on"] == 0 and p["off"] == 960 for p in paired) and
        any(p["channel"] == 1 and p["on"] == 480 and p["off"] == 1440 for p in paired),
        "offs pair per (channel,key) — cross-channel overlap never mispaired")
    add("durations-exact", sorted(p["off"] - p["on"] for p in paired) == [960, 960],
        "both durations exactly 960")

    # same-channel overlapping same-key: FIFO pairing — first on pairs first off
    events2 = [
        (0, 0x90, 0, [60, 90]),
        (240, 0x90, 0, [60, 85]),   # second same-key on while first still active
        (960, 0x80, 0, [60, 0]),
        (1440, 0x80, 0, [60, 0]),
    ]
    paired2 = pair_notes(events2)
    rows.append({"same_channel": paired2})
    add("same-channel-fifo", paired2[0]["on"] == 0 and paired2[0]["off"] == 960 and
        paired2[1]["on"] == 240 and paired2[1]["off"] == 1440,
        "FIFO pairing: first-on pairs first-off, durations 960/1200")

    # deterministic ordering at equal times: export ordering stable across runs
    notes = [{"on": 0, "off": 480, "key": 64, "vel": 80}, {"on": 0, "off": 480, "key": 60, "vel": 90}]
    t1 = export_track(notes, 0)
    t2 = export_track(list(reversed(notes)), 0)
    add("export-deterministic", t1 == t2,
        "byte-identical export regardless of input order — canonical sort")
    # equal-time ordering: offs before ons at same tick
    edge = [{"on": 480, "off": 960, "key": 60, "vel": 90}, {"on": 0, "off": 480, "key": 60, "vel": 88}]
    tb = export_track(edge, 0)
    idx_off = tb.find(bytes([0x80, 60, 0]))
    idx_on = tb.find(bytes([0x90, 60, 90]))
    add("equal-time-off-before-on", 0 < idx_off < idx_on,
        "at the shared boundary the off precedes the on in the byte stream")

    report = {
        "item": "RE-ORDER-68",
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
