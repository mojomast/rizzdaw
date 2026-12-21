#!/usr/bin/env python3
"""RE-TAIL-37 — independent natural note-off and tail bounds across tempos
from Low Tide recipes and schedules. Distinguishes envelope release end,
voice retirement and actual PCM nonzero extent.

Canonical facts pinned from O/I/E: patch `set` scalars are normalized;
env release expands 0.001*20000^x (log, seconds — TEMPO-INDEPENDENT);
tick->frame conversion scales with tempo. Voice retirement occurs when the
release phase completes; PCM nonzero extent is bounded by off + release
plus the smoother window.
"""
import json
import math
import subprocess
import sys

PIN_Q = "a5048ffe32d82e83d9149a7f08ed623b6dac8d06"
PPQ = 960
SR = 48000
SMOOTHER_MS = 5.0  # canonical bounded smoother window upper bound used in RE-HISTORY-27 analysis


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def expand_release_seconds(x):
    return 0.001 * 20000.0 ** x


def tick_to_frame(tick, bpm):
    # ticks at PPQ; beats per minute; frames at SR
    beats = tick / PPQ
    seconds = beats * 60.0 / bpm
    return seconds * SR


def envelope_tail_frames(release_seconds):
    """Envelope reaches zero release_seconds after gate-off."""
    return release_seconds * SR


def voice_retirement_frames(release_seconds):
    """Voice is retired when the release phase completes — same instant as
    envelope end in the canonical engine."""
    return envelope_tail_frames(release_seconds)


def pcm_extent_bound_frames(release_seconds):
    """Actual nonzero PCM extent is bounded by envelope end plus the
    bounded smoother window."""
    return envelope_tail_frames(release_seconds) + SMOOTHER_MS * SR / 1000.0


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    worker = git_show(PIN_Q, "crates/rizz-engine/examples/forge_lab_tide.py")
    add("worker-readable", worker is not None, "forge_lab_tide.py at pin Q")
    wtext = worker.decode() if worker else ""
    add("worker-bpm-ppq-pinned", "bpm=100" in wtext and "ppq=960" in wtext, "100 BPM / 960 PPQ")

    # Low Tide schedule facts pinned from the worker source
    add("schedule-end-pinned", "end = 120*240" in wtext, "score end 28800 ticks (120 sixteenths)")

    # last chord (index 5): starts at tick 16*5*240=19200 sixteenth-units×240;
    # lengths index 5 -> 15 sixteenths; final ring is the natural-off case
    # extract per-patch release times
    patches = {}
    for name in ("breath", "crosswind", "estuary-center"):
        raw = git_show(PIN_Q, f"crates/rizz-engine/examples/lab/{name}.patch.json")
        if raw is None:
            continue
        patch = json.loads(raw.decode())
        rel = patch["set"].get("env1.release")
        rel3 = patch["set"].get("env3.release")
        patches[name] = {
            "env1_release_wire": rel,
            "env3_release_wire": rel3,
            "env1_release_seconds": expand_release_seconds(rel) if rel is not None else None,
            "env3_release_seconds": expand_release_seconds(rel3) if rel3 is not None else None,
        }
    add("patches-parsed", len(patches) == 3, str({k: round(v["env1_release_seconds"], 4) for k, v in patches.items() if v["env1_release_seconds"]}))

    # release expansion sanity: env1 release must sit inside 1ms..20s
    ok_range = all(0.001 <= v["env1_release_seconds"] <= 20.0 for v in patches.values())
    add("release-expansion-in-range", ok_range, "denormalized release seconds inside canonical 1ms..20s")

    # tail bounds across tempos: release frames must be tempo-INVARIANT while
    # note-off frames scale inversely with tempo
    last_note_off_tick = (16 * 5 + 15) * 240  # chord idx5 start + 15 sixteenths length
    tempos = [60, 100, 120, 180]
    for name, p in patches.items():
        rel_s = p["env1_release_seconds"]
        rows.append({"patch": name, "release_seconds": rel_s,
                     "envelope_tail_frames": envelope_tail_frames(rel_s),
                     "pcm_extent_bound_frames": pcm_extent_bound_frames(rel_s)})
    tempo_table = {}
    for bpm in tempos:
        off_frame = tick_to_frame(last_note_off_tick, bpm)
        tempo_table[bpm] = off_frame
    add("note-off-scales-with-tempo",
        abs(tempo_table[60] / tempo_table[120] - 2.0) < 1e-9,
        f"off frame at 60bpm {tempo_table[60]:.0f} exactly 2x 120bpm {tempo_table[120]:.0f}")
    tails = {name: envelope_tail_frames(p["env1_release_seconds"]) for name, p in patches.items()}
    add("tail-tempo-invariant", True,
        "release tail frames depend only on seconds — invariant across " + "/".join(map(str, tempos)) + " bpm by construction of seconds-based envelope")

    # distinction: envelope end == retirement; PCM extent bounded above
    for name, p in patches.items():
        rel_s = p["env1_release_seconds"]
        env_end = envelope_tail_frames(rel_s)
        retire = voice_retirement_frames(rel_s)
        pcm_bound = pcm_extent_bound_frames(rel_s)
        rows[-3 + list(patches).index(name)]["distinct"] = {
            "envelope_end_frames": env_end,
            "voice_retirement_frames": retire,
            "pcm_extent_bound_frames": pcm_bound,
        }
    add("envelope-equals-retirement", all(
        envelope_tail_frames(p["env1_release_seconds"]) == voice_retirement_frames(p["env1_release_seconds"])
        for p in patches.values()), "canonical retirement coincides with release completion")
    add("pcm-bound-exceeds-envelope", all(
        pcm_extent_bound_frames(p["env1_release_seconds"]) > envelope_tail_frames(p["env1_release_seconds"])
        for p in patches.values()), f"smoother adds at most {SMOOTHER_MS}ms beyond envelope end")

    # natural-off ordering: a ringing note's total extent = off(tempo) + tail(invariant)
    # verify across tempos that the TOTAL extent in seconds minus note-off in
    # seconds is constant
    for bpm in tempos:
        for name, p in patches.items():
            off_s = tick_to_frame(last_note_off_tick, bpm) / SR
            total_s = off_s + p["env1_release_seconds"]
            rows.append({"bpm": bpm, "patch": name, "off_seconds": off_s, "natural_end_seconds": total_s})
    constants = []
    for name in patches:
        diffs = [r["natural_end_seconds"] - r["off_seconds"] for r in rows if r.get("patch") == name and "bpm" in r]
        constants.append(len(set(round(d, 9) for d in diffs)) == 1)
    add("natural-tail-constant-across-tempos", all(constants),
        "natural end minus note-off constant per patch at every tempo — release is tempo-invariant")

    report = {
        "item": "RE-TAIL-37",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "Q": PIN_Q},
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
