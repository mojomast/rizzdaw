#!/usr/bin/env python3
"""RE-CRC-56 — MIDI reader rejection: truncated chunks, invalid deltas,
inconsistent tempo track count. Valid running-status control must parse.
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


def strict_read(blob):
    """Strict SMF reader: returns (events, error)."""
    if len(blob) < 14 or blob[:4] != b'MThd':
        return None, "truncated header"
    hlen, fmt, ntrk, division = struct.unpack('>IHHH', blob[4:14])
    if hlen != 6:
        return None, "unsupported header length"
    pos = 8 + hlen
    if len(blob) < pos:
        return None, "truncated header"
    tracks = []
    for t in range(ntrk):
        if pos + 8 > len(blob) or blob[pos:pos + 4] != b'MTrk':
            return None, f"truncated chunk: track {t} header missing"
        tlen = struct.unpack('>I', blob[pos + 4:pos + 8])[0]
        if pos + 8 + tlen > len(blob):
            return None, f"truncated chunk: track {t} data short"
        data = blob[pos + 8:pos + 8 + tlen]
        pos += 8 + tlen
        events = []
        tick = 0
        p = 0
        running = 0
        while p < len(data):
            # VLQ delta — invalid if more than 4 bytes or unterminated
            v = 0
            count = 0
            while True:
                if p >= len(data):
                    return None, "invalid delta: unterminated VLQ"
                b = data[p]
                p += 1
                v = (v << 7) | (b & 0x7F)
                count += 1
                if count > 4:
                    return None, "invalid delta: VLQ too long"
                if not b & 0x80:
                    break
            tick += v
            if p >= len(data):
                return None, "truncated event"
            b = data[p]
            if b == 0xFF:
                p += 1
                kind = data[p]; p += 1
                ln = 0
                count = 0
                while True:
                    if p >= len(data):
                        return None, "invalid meta length"
                    lb = data[p]; p += 1
                    ln = (ln << 7) | (lb & 0x7F)
                    count += 1
                    if count > 4:
                        return None, "invalid meta length VLQ"
                    if not lb & 0x80:
                        break
                if p + ln > len(data):
                    return None, "truncated meta payload"
                payload = data[p:p + ln]; p += ln
                events.append((tick, 'meta', kind, payload))
                running = 0
                if kind == 0x2F:
                    break
                continue
            if b & 0x80:
                running = b
                p += 1
            elif running == 0:
                return None, "running status without prior status byte"
            status = running
            kb = status & 0xF0
            need = 1 if kb in (0xC0, 0xD0) else 2
            if p + need > len(data):
                return None, "truncated channel event"
            d = list(data[p:p + need]); p += need
            events.append((tick, hex(kb), status & 0x0F, d))
        tracks.append(events)
    # tempo consistency: type-1 files must have tempo map in track 0 only
    if fmt == 1 and ntrk > 1:
        tempo_tracks = sum(1 for tr in tracks if any(e[1] == 'meta' and e[2] == 0x51 for e in tr))
        if tempo_tracks > 1:
            return None, f"inconsistent tempo: tempo events in {tempo_tracks} tracks"
    return {"format": fmt, "division": division, "tracks": tracks}, None


def valid_control():
    """A running-status exercising valid file."""
    events = [(0, bytes([0x90, 60, 90])), (480, bytes([0x90, 64, 88])),  # running: same status
              (480, bytes([0x80, 60, 0])), (960, bytes([0x80, 64, 0]))]
    data = bytearray()
    prev = 0
    # deliberately compress: omit second 0x90 and second 0x80 (running status)
    data += vlq(0) + bytes([0x90, 60, 90])
    data += vlq(480) + bytes([64, 88])  # running status
    data += vlq(0) + bytes([0x80, 60, 0])
    data += vlq(480) + bytes([64, 0])  # running status
    data += b'\x00\xff\x2f\x00'
    return b'MThd' + struct.pack('>IHHH', 6, 0, 1, 960) + b'MTrk' + struct.pack('>I', len(data)) + bytes(data)


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # valid control parses
    good = valid_control()
    parsed, err = strict_read(good)
    add("valid-running-status-control", parsed is not None and err is None,
        err or f"{sum(len(t) for t in parsed['tracks'])} events recovered")

    # running status actually exercised: events parsed with correct values
    evs = parsed["tracks"][0] if parsed else []
    chan = [e for e in evs if e[1] in ('0x90', '0x80')]
    add("running-status-values-exact", len(chan) == 4 and chan[1][3] == [64, 88] and chan[3][3] == [64, 0],
        "compressed events decode to exact key/velocity pairs")

    # truncated chunk: cut the file mid-track
    trunc = good[:-10]
    _, err = strict_read(trunc)
    add("truncated-chunk-rejected", err is not None and "truncated" in err, err or "NOT REJECTED")

    # truncated header
    _, err = strict_read(good[:10])
    add("truncated-header-rejected", err == "truncated header", err or "NOT REJECTED")

    # invalid delta: 5-byte VLQ
    bad = bytearray(good)
    # craft a track with an overlong VLQ delta
    evil_events = bytes([0xFF, 0xFF, 0xFF, 0xFF, 0x7F]) + bytes([0x90, 60, 90]) + b'\x00\xff\x2f\x00'
    evil = b'MThd' + struct.pack('>IHHH', 6, 0, 1, 960) + b'MTrk' + struct.pack('>I', len(evil_events)) + evil_events
    _, err = strict_read(evil)
    add("invalid-delta-rejected", err is not None and "VLQ" in err, err or "NOT REJECTED")

    # running status without any prior status byte
    no_stat = bytes([0x00, 60, 90]) + b'\x00\xff\x2f\x00'
    badfile = b'MThd' + struct.pack('>IHHH', 6, 0, 1, 960) + b'MTrk' + struct.pack('>I', len(no_stat)) + no_stat
    _, err = strict_read(badfile)
    add("orphan-running-status-rejected", err is not None and "running status" in err, err or "NOT REJECTED")

    # inconsistent tempo: type-1 with tempo events in two tracks
    def track_with_tempo():
        d = vlq(0) + b'\xff\x51\x03' + (500000).to_bytes(3, 'big') + b'\x00\xff\x2f\x00'
        return b'MTrk' + struct.pack('>I', len(d)) + d
    multi = b'MThd' + struct.pack('>IHHH', 6, 1, 2, 960) + track_with_tempo() + track_with_tempo()
    _, err = strict_read(multi)
    add("inconsistent-tempo-rejected", err is not None and "tempo" in err, err or "NOT REJECTED")

    # consistent tempo control: tempo in track 0 only passes
    d2 = vlq(0) + bytes([0x90, 60, 90]) + vlq(480) + bytes([0x80, 60, 0]) + b'\x00\xff\x2f\x00'
    trk2 = b'MTrk' + struct.pack('>I', len(d2)) + d2
    okfile = b'MThd' + struct.pack('>IHHH', 6, 1, 2, 960) + track_with_tempo() + trk2
    parsed2, err2 = strict_read(okfile)
    add("single-tempo-track-accepted", parsed2 is not None, err2 or "ok")

    report = {
        "item": "RE-CRC-56",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "A": "790a4be3f1523a3abbb592c3f2eba4d774eb5b34"},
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
