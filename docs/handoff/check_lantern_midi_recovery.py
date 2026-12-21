#!/usr/bin/env python3
"""RE-LANTERN-45 — independent recovery of all note offsets and tempo/markers
from the MIDI emitted by pin 790a4be3 forge_lab_lantern.prepare +
forge_lab_midi.export. No renderer, audio or package involved.

The MIDI is produced by running the pinned scripts, then parsed with an
independent SMF type-1 reader and compared against the prepared score JSON.
"""
import json
import struct
import subprocess
import sys
from pathlib import Path

PIN = "790a4be3f1523a3abbb592c3f2eba4d774eb5b34"


def read_vlq(blob, pos):
    v = 0
    while True:
        b = blob[pos]
        pos += 1
        v = (v << 7) | (b & 0x7F)
        if not b & 0x80:
            return v, pos


def parse_smf(blob):
    """Independent type-1 parser: returns dict with division, per-track
    events (absolute ticks), tempo map, time signatures, markers, notes."""
    assert blob[:4] == b'MThd'
    hlen, fmt, ntrk, division = struct.unpack('>IHHH', blob[4:14])
    pos = 8 + hlen
    tracks = []
    for _ in range(ntrk):
        assert blob[pos:pos + 4] == b'MTrk'
        tlen = struct.unpack('>I', blob[pos + 4:pos + 8])[0]
        data = blob[pos + 8:pos + 8 + tlen]
        pos += 8 + tlen
        events = []
        tick = 0
        p = 0
        running = 0
        while p < len(data):
            delta, p = read_vlq(data, p)
            tick += delta
            b = data[p]
            if b == 0xFF:
                p += 1
                kind = data[p]; p += 1
                ln, p = read_vlq(data, p)
                payload = data[p:p + ln]; p += ln
                events.append((tick, 'meta', kind, payload))
                if kind == 0x2F:
                    break
                running = 0  # meta events clear running status per spec
                continue
            if b & 0x80:
                running = b
                p += 1
            status = running
            kb = status & 0xF0
            ch = status & 0x0F
            if kb in (0x90, 0x80, 0xA0, 0xB0, 0xE0):
                d = list(data[p:p + 2]); p += 2
            elif kb in (0xC0, 0xD0):
                d = list(data[p:p + 1]); p += 1
            else:
                raise ValueError(f"unhandled {status:#x}")
            events.append((tick, hex(kb), ch, d))
        tracks.append(events)
    return {"division": division, "format": fmt, "tracks": tracks}


def recover_notes(track_events):
    """Pair note-ons with note-offs into (on, off, key, velocity) per track."""
    notes = []
    open_notes = {}
    for tick, kind, ch, d in track_events:
        if kind == '0x90' and d[1] > 0:
            open_notes.setdefault((ch, d[0]), []).append((tick, d[1]))
        elif kind == '0x80' or (kind == '0x90' and d[1] == 0):
            key = (ch, d[0])
            if key in open_notes and open_notes[key]:
                start, vel = open_notes[key].pop(0)
                notes.append((start, tick, d[0], vel))
    return sorted(notes)


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    midi_path = Path("/tmp/lantern/lantern.mid")
    prepared = Path("/tmp/lantern/prepared")
    if not midi_path.exists():
        add("midi-present", False, "run prepare+export first")
    else:
        add("midi-present", True, f"{midi_path.stat().st_size} bytes")
    blob = midi_path.read_bytes()
    smf = parse_smf(blob)
    add("type1-division-960", smf["format"] == 1 and smf["division"] == 960,
        f"format {smf['format']} division {smf['division']}")
    add("track-count", len(smf["tracks"]) == 8, f"{len(smf['tracks'])} tracks (conductor + 7 instruments)")

    # --- conductor recovery: tempo, time signature, markers ---
    conductor = smf["tracks"][0]
    tempo_events = [e for e in conductor if e[1] == 'meta' and e[2] == 0x51]
    ts_events = [e for e in conductor if e[1] == 'meta' and e[2] == 0x58]
    markers = [(e[0], e[3].decode('ascii')) for e in conductor if e[1] == 'meta' and e[2] == 0x06]
    trackname = [e for e in conductor if e[1] == 'meta' and e[2] == 0x03]
    uspq = int.from_bytes(tempo_events[0][3], 'big')
    add("tempo-recovered", uspq == 600000, f"{uspq} us/quarter = {60000000/uspq:.1f} BPM")
    ts = ts_events[0][3]
    add("timesig-recovered", ts[0] == 4 and ts[1] == 2, f"{ts[0]}/{2**ts[1]}")
    expected_sections = [(1, 'Embers'), (5, 'Crossing'), (13, 'Undertow'), (19, 'Lift'), (23, 'Lanterns'), (29, 'Shore')]
    want_markers = [((bar - 1) * 4 * 960, title) for bar, title in expected_sections]
    add("markers-exact", markers == want_markers,
        f"{len(markers)} section markers at exact bar ticks" if markers == want_markers else f"got {markers}")
    rows.append({"conductor": {"tempo_us_per_quarter": uspq, "markers": markers,
                               "track_name": trackname[0][3].decode('ascii') if trackname else None}})

    # --- per-track note recovery vs prepared score JSON ---
    mix = json.loads((prepared / "mix.json").read_bytes())
    names = list(mix["tracks"].keys())
    all_match = True
    total_notes = 0
    for idx, name in enumerate(names):
        track = smf["tracks"][idx + 1]
        notes = recover_notes(track)
        end, raw = json.loads((prepared / f"{name}.score.json").read_bytes())
        expected = sorted((int(a), int(b), int(k), int(v)) for a, b, k, v, lane in raw)
        got = sorted((int(a), int(b), int(k), int(v)) for a, b, k, v in notes)
        match = got == expected
        all_match = all_match and match
        total_notes += len(got)
        rows.append({"track": name, "channel": idx, "notes_recovered": len(got),
                     "matches_score_json": match,
                     "first_note": got[0] if got else None, "last_off": max((g[1] for g in got), default=0)})
        if not match:
            diffs = [f"expected {e} got {g}" for e, g in zip(expected, got) if e != g][:3]
            add(f"recover-{name}", False, "; ".join(diffs) or f"count {len(got)} vs {len(expected)}")
    add("all-note-offsets-recovered", all_match,
        f"every note on/off/key/velocity in all 7 tracks identical to score JSON ({total_notes} notes)")

    # channel assignment: each track on its own channel 0..6
    chans = set()
    for idx in range(7):
        for tick, kind, ch, d in smf["tracks"][idx + 1]:
            if kind in ('0x90', '0x80'):
                chans.add((idx, ch))
    add("channel-per-track", all(i == c for i, c in chans), "track i exclusively on channel i")

    # within bounds: no note exceeds the 33-bar end
    end_tick = 33 * 4 * 960
    over = [(n, r["last_off"]) for n, r in zip(names, rows[1:]) if r.get("last_off", 0) > end_tick]
    add("notes-within-33-bars", not over, f"end tick {end_tick}; overs: {over or 'none'}")

    report = {
        "item": "RE-LANTERN-45",
        "input_pin": PIN,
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
