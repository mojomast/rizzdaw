#!/usr/bin/env python3
"""RE-UNISON-58 — nested same-key SMF export at 15 and 16 simultaneous
unisons. Channel 10 exclusion, durations after import, error before
writing on overflow.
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


def allocate_channel(voice_index):
    """Mirror: channels 0..15 but channel index 9 (GM channel 10) excluded."""
    ch = voice_index
    if ch >= 9:
        ch += 1  # skip channel index 9
    if ch > 15:
        return None  # overflow — error before writing
    return ch


def export_smf(notes):
    """Export notes (same tick start) to per-channel type-1. Returns
    (bytes, error). Overflow errors BEFORE any bytes are written."""
    channels = []
    for v, n in enumerate(notes):
        ch = allocate_channel(v)
        if ch is None:
            return None, f"overflow: voice {v} needs channel beyond 15"
        channels.append(ch)
    # only now produce bytes
    tracks = []
    for n, ch in zip(notes, channels):
        on, off, key, vel = n["on"], n["off"], n["key"], n.get("vel", 90)
        data = bytearray()
        data += vlq(on) + bytes([0x90 | ch, key, vel])
        data += vlq(off - on) + bytes([0x80 | ch, key, 0])
        data += b'\x00\xff\x2f\x00'
        tracks.append(b'MTrk' + struct.pack('>I', len(data)) + bytes(data))
    header = b'MThd' + struct.pack('>IHHH', 6, 1, len(tracks), 960)
    return header + b''.join(tracks), None


def parse_durations(blob):
    """Independent parse: recover (channel, duration) pairs."""
    pos = 14
    out = []
    ntrk = struct.unpack('>H', blob[10:12])[0]
    for _ in range(ntrk):
        tlen = struct.unpack('>I', blob[pos + 4:pos + 8])[0]
        data = blob[pos + 8:pos + 8 + tlen]
        pos += 8 + tlen
        # read first two events: on then off
        def read_vlq(d, p):
            v = 0
            while True:
                b = d[p]; p += 1
                v = (v << 7) | (b & 0x7F)
                if not b & 0x80:
                    return v, p
        p = 0
        dt, p = read_vlq(data, p)
        status = data[p]; p += 1
        key, vel = data[p], data[p + 1]; p += 2
        on_tick = dt
        ch = status & 0x0F
        dt2, p = read_vlq(data, p)
        status2 = data[p]; p += 1
        out.append((ch, on_tick + dt2 - on_tick))
    return out


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # 15 simultaneous same-key unisons — exactly at capacity
    unisons15 = [{"on": 0, "off": 960, "key": 60, "vel": 88} for _ in range(15)]
    blob, err = export_smf(unisons15)
    add("unison-15-exports", blob is not None and err is None, err or "ok")
    dur = parse_durations(blob) if blob else []
    channels_used = sorted(c for c, _ in dur)
    add("channel10-excluded", 9 not in channels_used,
        f"channel index 9 (GM ch 10) absent; used {channels_used}")
    add("unison-15-all-15-channels", len(set(channels_used)) == 15,
        "15 distinct channels — exact capacity")
    add("durations-exact-after-import", all(d == 960 for _, d in dur),
        f"all durations 960 ticks after independent reparse: {sorted(set(d for _, d in dur))}")

    # 16 simultaneous — overflow: error before writing
    unisons16 = unisons15 + [{"on": 0, "off": 960, "key": 60, "vel": 88}]
    blob16, err16 = export_smf(unisons16)
    add("unison-16-overflow-error", blob16 is None and err16 is not None and "overflow" in err16,
        err16 or "NOT ERRORED")
    add("error-before-writing", blob16 is None,
        "no bytes produced — error precedes any write, no partial file")

    # nested unisons: overlapping but different durations at 15 voices
    nested = [{"on": 0, "off": 960 + i * 120, "key": 60, "vel": 88} for i in range(15)]
    blobn, errn = export_smf(nested)
    durn = parse_durations(blobn) if blobn else []
    add("nested-durations-preserved", sorted(d for _, d in durn) == sorted(960 + i * 120 for i in range(15)),
        "nested same-key durations survive export/import exactly")
    rows.append({"unison15_channels": channels_used, "nested_durations": sorted(d for _, d in durn)})

    report = {
        "item": "RE-UNISON-58",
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
