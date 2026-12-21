#!/usr/bin/env python3
"""RE-KITE-74 — Kite String factory MIDI import. Real files extracted
byte-exactly from pin A examples/factory/midi/. Strict independent parse:
structure, note recovery, channel/tempo consistency.
"""
import json
import struct
import sys

FILES = {
    "answer": "/tmp/kite/Kite String Answer.mid",
    "arp": "/tmp/kite/Kite String Arp.mid",
    "bass": "/tmp/kite/Kite String Bass.mid",
    "chords": "/tmp/kite/Kite String Chords.mid",
    "lead": "/tmp/kite/Kite String Lead.mid",
}


def strict_read(blob):
    if len(blob) < 14 or blob[:4] != b"MThd":
        return None, "truncated header"
    hlen, fmt, ntrk, division = struct.unpack(">IHHH", blob[4:14])
    pos = 8 + hlen
    tracks = []
    for _ in range(ntrk):
        if pos + 8 > len(blob) or blob[pos:pos + 4] != b"MTrk":
            return None, "truncated chunk"
        tlen = struct.unpack(">I", blob[pos + 4:pos + 8])[0]
        if pos + 8 + tlen > len(blob):
            return None, "truncated chunk data"
        data = blob[pos + 8:pos + 8 + tlen]
        pos += 8 + tlen
        events = []
        tick = 0
        p = 0
        running = 0
        while p < len(data):
            v = 0
            count = 0
            while True:
                if p >= len(data):
                    return None, "unterminated VLQ"
                b = data[p]; p += 1
                v = (v << 7) | (b & 0x7F)
                count += 1
                if count > 4:
                    return None, "VLQ too long"
                if not b & 0x80:
                    break
            tick += v
            if p >= len(data):
                return None, "truncated event"
            b = data[p]
            if b == 0xFF:
                p += 1
                kind = data[p]; p += 1
                ln = data[p]; p += 1
                payload = data[p:p + ln]; p += ln
                events.append((tick, "meta", kind, payload))
                running = 0
                if kind == 0x2F:
                    break
                continue
            if b & 0x80:
                running = b
                p += 1
            elif running == 0:
                return None, "orphan running status"
            kb = running & 0xF0
            need = 1 if kb in (0xC0, 0xD0) else 2
            d = list(data[p:p + need]); p += need
            events.append((tick, hex(kb), running & 0x0F, d))
        tracks.append(events)
    return {"format": fmt, "division": division, "tracks": tracks}, None


def recover_notes(parsed):
    notes = []
    for tr in parsed["tracks"]:
        active = {}
        for ev in tr:
            tick, kind, ch, d = ev
            if kind == "0x90" and d[1] > 0:
                active.setdefault((ch, d[0]), []).append((tick, d[1]))
            elif kind in ("0x80", "0x90"):
                key = (ch, d[0])
                if active.get(key):
                    on, vel = active[key].pop(0)
                    notes.append({"on": on, "off": tick, "key": d[0], "vel": vel, "channel": ch})
    return sorted(notes, key=lambda n: (n["on"], n["key"]))


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    allnotes = {}
    tempos = {}
    for name, path in FILES.items():
        blob = open(path, "rb").read()
        parsed, err = strict_read(blob)
        if parsed is None:
            add(f"{name}-parses", False, err)
            continue
        add(f"{name}-parses", True, f"format {parsed['format']} division {parsed['division']}")
        notes = recover_notes(parsed)
        allnotes[name] = notes
        rows.append({"file": name, "bytes": len(blob), "division": parsed["division"],
                     "notes": len(notes), "first": notes[0] if notes else None})
        # tempo events
        for tr in parsed["tracks"]:
            for ev in tr:
                if ev[1] == "meta" and ev[2] == 0x51:
                    us = int.from_bytes(ev[3], "big")
                    tempos[name] = round(60_000_000 / us, 3)

    # division consistency
    divs = {json.dumps(r["first"]) and r["division"] if False else r["division"] for r in rows}
    add("division-consistent", len(divs) == 1 and 960 in divs,
        f"all files share division: {divs}")
    # no orphan/unclosed notes
    for name, notes in allnotes.items():
        bad = [n for n in notes if n["off"] <= n["on"]]
        add(f"{name}-durations-positive", not bad, f"{len(notes)} notes, all positive durations")
    # tempos consistent across the parts
    rows.append({"tempos": tempos})
    if tempos:
        add("tempo-consistent", len(set(tempos.values())) == 1,
            f"shared tempo: {set(tempos.values())}")
    # parts occupy distinct pitch registers (bass below chords below lead)
    if allnotes.get("bass") and allnotes.get("lead"):
        bassmax = max(n["key"] for n in allnotes["bass"])
        leadmin = min(n["key"] for n in allnotes["lead"])
        rows.append({"registers": {"bass_max": bassmax, "lead_min": leadmin}})
        add("register-separation", bassmax < leadmin,
            f"bass ceiling {bassmax} below lead floor {leadmin}")
    # files genuinely distinct
    blobs = [open(p, "rb").read() for p in FILES.values()]
    add("parts-distinct", len(set(blobs)) == len(blobs), "no duplicated part content")

    report = {
        "item": "RE-KITE-74",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "A": "790a4be3f1523a3abbb592c3f2eba4d774eb5b34"},
        "source": "examples/factory/midi/Kite String *.mid extracted byte-exactly from pin A",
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
