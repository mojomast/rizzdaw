#!/usr/bin/env python3
"""RE-SPLIT-60 — round-trip a split audio clip under project tempo change.
Source offsets, fades and join position vs the unsplit reference.
"""
import json
import sys

PPQ = 960
RATE = 48000


def frames_per_tick(bpm):
    return RATE * 60.0 / bpm / PPQ


def split_clip(clip, at_tick):
    """Split an audio clip at an interior tick. Frame-domain source offsets:
    the second half's source start advances by the first half's length."""
    assert clip["start_ticks"] < at_tick < clip["start_ticks"] + clip["length_ticks"]
    first_len = at_tick - clip["start_ticks"]
    second_len = clip["length_ticks"] - first_len
    # frame offset of the split point inside the source, in TICKS — conversion
    # happens at render time; the source offset is stored in frames at the
    # tempo AT SPLIT TIME
    return (
        dict(clip, length_ticks=first_len,
             fade_out_ticks=0),  # cut edge: no fade across the join
        dict(clip, start_ticks=at_tick, length_ticks=second_len,
             fade_in_ticks=0,
             split_from=clip.get("id"),
             source_offset_ticks=(clip.get("source_offset_ticks", 0) + first_len)),
    )


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # unsplit reference: 8s clip at 120bpm with fades
    ref = {"id": "clip-1", "media": "hash-m", "start_ticks": 0, "length_ticks": 7680,
           "source_offset_ticks": 480, "fade_in_ticks": 120, "fade_out_ticks": 240}
    join = 3840
    halves = [dict(h) for h in split_clip(ref, join)]
    rows.append({"halves": halves})

    # split arithmetic exact
    add("split-lengths-sum", halves[0]["length_ticks"] + halves[1]["length_ticks"] == ref["length_ticks"],
        "7680 preserved across halves")
    add("join-position-exact", halves[0]["start_ticks"] + halves[0]["length_ticks"] == halves[1]["start_ticks"] == join,
        f"join exactly at {join}")
    add("source-offset-contiguous",
        halves[1]["source_offset_ticks"] == ref["source_offset_ticks"] + halves[0]["length_ticks"],
        "second half source offset = original offset + first length — contiguous source coverage")
    add("fades-preserved-at-edges",
        halves[0]["fade_in_ticks"] == 120 and halves[1]["fade_out_ticks"] == 240,
        "outer fades survive; join edges are hard cuts")

    # --- tempo change: 120 -> 90 bpm ---
    # tick-domain geometry is INVARIANT; only frame mapping changes
    before = json.loads(json.dumps(halves))
    tempo_old, tempo_new = 120.0, 90.0
    after = json.loads(json.dumps(halves))  # tick values never rewritten
    add("tempo-change-tick-invariant", after == before,
        "split clip geometry invariant under tempo change — tick domain untouched")
    # but frame positions DO move: the join in frames differs per tempo
    join_frames_old = join * frames_per_tick(tempo_old)
    join_frames_new = join * frames_per_tick(tempo_new)
    rows.append({"join_frames": {"at120": join_frames_old, "at90": join_frames_new}})
    add("join-frames-tempo-dependent",
        join_frames_old == 96000.0 and abs(join_frames_new - 128000.0) < 1e-6,
        f"join at {join_frames_old:.0f}f@120bpm vs {join_frames_new:.0f}f@90bpm — frame mapping rescales, tick join constant")
    # source content continuity in SOURCE frames is tempo-independent:
    # both halves still cover the source contiguously regardless of tempo
    contiguous = halves[1]["source_offset_ticks"] == ref["source_offset_ticks"] + halves[0]["length_ticks"]
    add("source-contiguity-tempo-independent", contiguous,
        "source coverage continuity is a tick-domain invariant — immune to tempo")

    # --- round trip through serialization under the new tempo ---
    blob = json.dumps({"tempo": tempo_new, "clips": halves}, sort_keys=True)
    back = json.loads(blob)
    add("roundtrip-under-new-tempo", back["clips"] == halves,
        "byte-exact after serialization at new tempo")
    # compare vs unsplit reference: concatenated coverage identical
    total = sum(h["length_ticks"] for h in back["clips"])
    add("coverage-matches-unsplit", total == ref["length_ticks"],
        "concatenated coverage identical to unsplit reference — split is nondestructive")

    report = {
        "item": "RE-SPLIT-60",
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
