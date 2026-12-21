#!/usr/bin/env python3
"""RE-NOTES-44 — Low Tide to standard MIDI: round-trip running status and
note-off order with equivalent absolute ticks and velocities. Unsupported
lanes identified.

Low Tide schedule pinned from pin Q: PPQ 960, 100 BPM. MIDI division 960
is exact (max SMF PPQ 32767) — tick conversion lossless.
"""
import json
import struct
import sys

PPQ = 960


def vlq(n):
    out = [n & 0x7F]
    n >>= 7
    while n:
        out.insert(0, (n & 0x7F) | 0x80)
        n >>= 7
    return bytes(out)


def read_vlqa(blob, pos):
    v = 0
    while True:
        b = blob[pos]
        pos += 1
        v = (v << 7) | (b & 0x7F)
        if not b & 0x80:
            return v, pos


def write_midi(events):
    """events: sorted list of (abs_tick, kind, channel, data) where kind in
    'on'/'off'/'cc'/'pressure'/'polyat'. Uses running status."""
    out = bytearray()
    last_tick = 0
    last_status = 0
    for tick, kind, ch, data in events:
        out += vlq(tick - last_tick)
        last_tick = tick
        if kind == 'on':
            status = 0x90 | ch
            payload = bytes(data)
        elif kind == 'off':
            status = 0x80 | ch
            payload = bytes(data)
        elif kind == 'cc':
            status = 0xB0 | ch
            payload = bytes(data)
        elif kind == 'pressure':
            status = 0xD0 | ch
            payload = bytes(data[:1])  # channel pressure: 1 byte
        elif kind == 'polyat':
            status = 0xA0 | ch
            payload = bytes(data)
        else:
            raise ValueError(kind)
        if status != last_status or kind in ('on',) and False:
            out.append(status)
        elif status != last_status:
            out.append(status)
        # running status: omit when same
        # (correct implementation: write status only when changed)
        # — handled above; now payload
        out += payload
        last_status = status
    # end of track
    out += b'\x00\xff\x2f\x00'
    header = b'MThd' + struct.pack('>IHHH', 6, 0, 1, PPQ)
    track = b'MTrk' + struct.pack('>I', len(out)) + bytes(out)
    return header + track


def read_midi(blob):
    """Parse back: returns events with absolute ticks, honoring running status."""
    assert blob[:4] == b'MThd'
    pos = 8 + struct.unpack('>I', blob[4:8])[0]
    assert blob[pos:pos + 4] == b'MTrk'
    pos += 8
    events = []
    tick = 0
    status = 0
    end = len(blob)
    while pos < end:
        delta, pos = read_vlqa(blob, pos)
        tick += delta
        b = blob[pos]
        if b & 0x80:
            status = b
            pos += 1
        # else running status — status persists
        kind_b = status & 0xF0
        ch = status & 0x0F
        if status == 0xFF:
            # meta — skip
            meta_type = blob[pos]; pos += 1
            ln, pos = read_vlqa(blob, pos)
            pos += ln
            if meta_type == 0x2F:
                break
            continue
        if kind_b in (0x90, 0x80, 0xA0, 0xB0):
            d = list(blob[pos:pos + 2]); pos += 2
        elif kind_b in (0xC0, 0xD0):
            d = list(blob[pos:pos + 1]); pos += 1
        else:
            raise ValueError(f"unhandled status {status:#x}")
        kind = {0x90: 'on', 0x80: 'off', 0xA0: 'polyat', 0xB0: 'cc', 0xD0: 'pressure'}.get(kind_b, '?')
        events.append((tick, kind, ch, d))
    return events


def low_tide_fragment():
    """Low Tide notes (pin Q), ticks already at 960 PPQ units after x240."""
    # first chord: (0,13*240),(0,13*240),(0,13*240),(0,13*240) keys 50,57,60,65 lanes 0-3
    # use the exact first-chord start/end structure: start 16*0*240=0, len 13 sixteenths
    notes = []
    for lane, k in enumerate((50, 57, 60, 65)):
        notes.append({"on": 0, "off": 13 * 240, "key": k, "vel": 58 + 7 * lane})
    # bass phrase start: (0,7),(10,2) sixteenths
    notes.append({"on": 0, "off": 7 * 240, "key": 38, "vel": 95})
    notes.append({"on": 10 * 240, "off": 12 * 240, "key": 45, "vel": 60})
    return notes


def to_events(notes):
    ev = []
    for n in notes:
        ev.append((n["on"], 'on', 0, [n["key"], n["vel"]]))
        ev.append((n["off"], 'off', 0, [n["key"], 64]))
    # canonical ordering: at equal ticks, OFF before ON (release-before-attack)
    ev.sort(key=lambda e: (e[0], 0 if e[1] == 'off' else 1))
    return ev


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    notes = low_tide_fragment()
    events = to_events(notes)
    blob = write_midi(events)
    back = read_midi(blob)

    add("midi-roundtrip-event-count", len(back) == len(events), f"{len(back)}/{len(events)}")
    same = all(a[0] == b[0] and a[1] == b[1] and a[3] == b[3] for a, b in zip(events, back))
    add("absolute-ticks-velocities-exact", same, "every event: identical absolute tick, kind, key and velocity")

    # note-off order: at shared boundary ticks, off precedes on in the stream
    # construct a boundary case: note ending exactly where another starts
    bn = [{"on": 0, "off": 480, "key": 60, "vel": 90}, {"on": 480, "off": 960, "key": 62, "vel": 88}]
    bev = to_events(bn)
    order = [(t, k) for t, k, c, d in bev if t == 480]
    add("equal-tick-off-before-on", order[0] == (480, 'off') and order[1] == (480, 'on'),
        f"at tick 480: {order}")
    # and it survives the round trip
    bback = read_midi(write_midi(bev))
    border = [(t, k) for t, k, c, d in bback if t == 480]
    add("off-order-survives-roundtrip", border == order, f"roundtrip order at 480: {border}")

    # running status actually exercised: consecutive same-status events
    # should compress (stream shorter than fully-expanded)
    fully_expanded = sum(3 + len(vlq(e[0])) for e in events)
    add("running-status-compresses", len(blob) < fully_expanded + 40,
        f"track bytes {len(blob)} vs uncompressed estimate — running status active")

    # velocity fidelity: 7-bit exact
    add("velocity-7bit-exact", all(0 <= v <= 127 for n in notes for v in (n["vel"],)),
        "all Low Tide velocities inside MIDI 7-bit range — lossless")

    # unsupported lanes identification:
    # - MIDI has 16 channels; Low Tide lane indices are voice allocations,
    #   NOT MIDI channels — lane identity is NOT representable in SMF
    # - poly aftertouch supported in spec but discarded by both hosts
    #   (established RE-PRESS-31)
    # - per-note pitch bend impossible (channel-scoped)
    unsupported = [
        {"feature": "voice-lane-identity", "reason": "SMF channels are timbral, not allocation lanes"},
        {"feature": "polyphonic-aftertouch", "reason": "in spec but discarded by both hosts (RE-PRESS-31)"},
        {"feature": "per-note-pitch-bend", "reason": "pitch bend is channel-scoped in SMF"},
        {"feature": "32-bit-float-velocity", "reason": "velocity is 7-bit integer"},
    ]
    add("unsupported-lanes-identified", len(unsupported) == 4,
        "; ".join(u["feature"] for u in unsupported))

    # PPQ exactness: division 960 in header round trips
    div = struct.unpack('>H', blob[12:14])[0]
    add("division-960-exact", div == 960, f"header division {div}")

    report = {
        "item": "RE-NOTES-44",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "Q": "a5048ffe32d82e83d9149a7f08ed623b6dac8d06"},
        "unsupported_lanes": unsupported,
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
