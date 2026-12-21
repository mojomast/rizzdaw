#!/usr/bin/env python3
"""RE-ROLL-75 — reproducible 16-bar 120 BPM four-part editing fixture:
drums, bass, Dm/C/Bb/A chords, late lead. Cross-bar overlaps, velocity,
FX and automation. Original and edited copies reopen independently.

Deterministic generator: same output bytes every run.
"""
import json
import sys

PPQ = 960
BAR = PPQ * 4
BARS = 16
END = BAR * BARS  # 61440


def drum_part():
    notes = []
    for bar in range(BARS):
        base = bar * BAR
        for beat in range(4):
            notes.append({"on": base + beat * PPQ, "off": base + beat * PPQ + 120, "key": 36, "vel": 100})  # kick
        for beat in (1, 3):
            notes.append({"on": base + beat * PPQ, "off": base + beat * PPQ + 180, "key": 38, "vel": 92})  # snare
        for eighth in range(8):
            vel = 70 if eighth % 2 == 0 else 55
            notes.append({"on": base + eighth * (PPQ // 2), "off": base + eighth * (PPQ // 2) + 60, "key": 42, "vel": vel})  # hats
    return notes


def bass_part():
    # roots D C Bb A per 4-bar phrase; cross-bar overlap on phrase ends
    roots = [50, 48, 46, 45]  # D3 C3 Bb2 A2
    notes = []
    for phrase in range(4):
        for bar_in in range(4):
            bar = phrase * 4 + bar_in
            root = roots[bar_in]
            on = bar * BAR
            off = on + BAR
            if bar_in == 3:
                off += 240  # cross-bar overlap into next phrase
            notes.append({"on": on, "off": off, "key": root, "vel": 88})
    return notes


def chord_part():
    # Dm C Bb A triads, one per bar cycling; sustained with overlap
    triads = [
        [62, 65, 69],  # Dm
        [60, 64, 67],  # C
        [58, 62, 65],  # Bb
        [57, 61, 64],  # A
    ]
    notes = []
    for bar in range(BARS):
        chord = triads[bar % 4]
        on = bar * BAR
        off = on + BAR + 120  # slight cross-bar overlap
        for i, key in enumerate(chord):
            notes.append({"on": on, "off": off, "key": key, "vel": 74 - i * 4})
    return notes


def lead_part():
    # enters late — bar 9 — sparse melodic figure
    scale = [69, 72, 74, 76, 77, 79, 81]
    notes = []
    pos = 8 * BAR
    idx = 0
    while pos < END - PPQ:
        length = PPQ if idx % 3 else PPQ * 2
        notes.append({"on": pos, "off": pos + length, "key": scale[idx % len(scale)], "vel": 80 + (idx % 5)})
        pos += length + (PPQ // 2 if idx % 4 == 0 else 0)
        idx += 1
    return notes


def build():
    doc = {
        "fixture": "RE-ROLL-75-editing",
        "ppq": PPQ,
        "tempo": 120.0,
        "bars": BARS,
        "tracks": [
            {"id": "drums", "name": "Drums", "notes": drum_part(),
             "fx": [{"kind": "compressor", "threshold_db": -12.0, "ratio": 3.0}]},
            {"id": "bass", "name": "Bass", "notes": bass_part(),
             "fx": [{"kind": "eq-lowshelf", "gain_db": 2.5}]},
            {"id": "chords", "name": "Chords", "notes": chord_part(), "fx": []},
            {"id": "lead", "name": "Lead", "notes": lead_part(),
             "fx": [{"kind": "delay", "time": "3/8", "feedback": 0.35, "mix": 0.22}]},
        ],
        "automation": {
            "lead.filter1.cutoff": [
                {"tick": 8 * BAR, "value": 0.3, "shape": "step"},
                {"tick": 12 * BAR, "value": 0.85, "shape": "step"},
                {"tick": 14 * BAR, "value": 0.5, "shape": "step"},
            ],
        },
    }
    return doc


def main():
    doc = build()
    blob = json.dumps(doc, sort_keys=True, separators=(",", ":"))
    if "--write" in sys.argv:
        path = sys.argv[sys.argv.index("--write") + 1]
        with open(path, "w") as f:
            json.dump(doc, f, indent=1, sort_keys=True)
        print(f"written {path}")
    # determinism check
    blob2 = json.dumps(build(), sort_keys=True, separators=(",", ":"))
    print("deterministic" if blob == blob2 else "NONDETERMINISTIC")
    print(f"notes: {sum(len(t['notes']) for t in doc['tracks'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
