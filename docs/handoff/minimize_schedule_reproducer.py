#!/usr/bin/env python3
"""RE-REPLAY-17 — regression reproducer minimization for musical schedules.

When a lab comparison fails, the failing schedule is minimized to a
replayable PREFIX truncated just past the divergence, preserving note IDs,
pedal (sustain) state and tempo (transport) context, so QA/Linux replay the
smallest schedule that still carries the failure.

Schedule schema (pin A forge_lab portable reference):
  version, channel, fixture, frames, hz,
  notes: [{note_id, on, off, pitch, tick, velocity, velocity_midi}]
  sustain: [{frame, down}] pedal events (stateful)
  transport: [{bpm, frame, ppq}] tempo map
  linear_normalized: automation lanes

Minimization contract for divergence at frame D with render tail T:
  cut = D + T. Output frames = cut.
  - notes with on >= cut dropped (cannot influence the window)
  - notes with on < cut kept with original note_id/pitch/velocity/tick;
    off clamped to cut (boundary-close) so the prefix is renderable
  - sustain events: prefix of events with frame < cut — pedal STATE at cut
    is exactly reconstructable from the prefix because events are ordered
  - transport: entries with frame < cut; the active tempo at cut is the
    last retained entry (tempo context preserved)
  - automation lanes: events with frame < cut
  Output is a well-formed schedule that replays identically to the original
  over [0, cut) for a deterministic renderer.

Validation is synthetic per the queue item: dropped-off and shifted event
failures against reference schedules derived from the pin-A portable
reference, plus structural invariants (ID preservation, idempotence,
monotonicity). No host execution.
"""
import copy
import json
import subprocess
import sys

PIN_A = "ffc99d7f5d6ab2440b776a45a7d39172ae24b553"


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def minimize(schedule, divergence_frame, tail):
    """Minimize to a replayable prefix. Pure function; input not mutated."""
    cut = divergence_frame + tail
    out = copy.deepcopy(schedule)
    out["frames"] = cut

    notes = []
    for note in schedule.get("notes", []):
        if note["on"] >= cut:
            continue
        n = dict(note)
        if n["off"] > cut:
            n["off"] = cut
        notes.append(n)
    out["notes"] = notes

    out["sustain"] = [e for e in schedule.get("sustain", []) if e.get("frame", 0) < cut]
    out["transport"] = [e for e in schedule.get("transport", []) if e.get("frame", 0) < cut]
    lanes = {}
    for lane, events in schedule.get("linear_normalized", {}).items():
        lanes[lane] = [e for e in events if e.get("frame", 0) < cut]
    out["linear_normalized"] = lanes
    return out


def pedal_state_at(sustain_events, frame):
    """Reconstruct pedal state at a frame from an event prefix."""
    down = False
    for e in sorted(sustain_events, key=lambda x: x.get("frame", 0)):
        if e.get("frame", 0) >= frame:
            break
        down = bool(e.get("down"))
    return down


def tempo_at(transport, frame):
    entries = [e for e in transport if e.get("frame", 0) <= frame]
    return entries[-1]["bpm"] if entries else None


def synth_schedule():
    """Synthetic 8-note schedule with pedal and tempo context, shaped like
    the pin-A portable reference but self-contained."""
    notes = []
    for i in range(8):
        on = i * 11025
        notes.append({
            "note_id": i, "on": on, "off": on + 9000, "pitch": 38 + (i % 4),
            "tick": i * 480, "velocity": 0.5 + i * 0.05, "velocity_midi": 64 + i * 4,
        })
    return {
        "version": 1, "channel": 0, "fixture": "synthetic", "hz": 44100,
        "frames": 100000,
        "notes": notes,
        "sustain": [
            {"frame": 5000, "down": True},
            {"frame": 40000, "down": False},
            {"frame": 60000, "down": True},
            {"frame": 90000, "down": False},
        ],
        "transport": [
            {"bpm": 120, "frame": 0, "ppq": 0},
            {"bpm": 96, "frame": 30000, "ppq": 1440},
            {"bpm": 120, "frame": 70000, "ppq": 2880},
        ],
        "linear_normalized": {"cutoff": [
            {"frame": 0, "value": 0.5},
            {"frame": 45000, "value": 0.9},
            {"frame": 80000, "value": 0.2},
        ]},
    }


def drop_off(schedule, note_id):
    """Synthetic dropped-off failure: remove a note's off (extends to end)."""
    out = copy.deepcopy(schedule)
    for n in out["notes"]:
        if n["note_id"] == note_id:
            n["off"] = out["frames"]
    return out


def shift_event(schedule, note_id, delta):
    """Synthetic shifted failure: move a note in time."""
    out = copy.deepcopy(schedule)
    for n in out["notes"]:
        if n["note_id"] == note_id:
            n["on"] += delta
            n["off"] += delta
    return out


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    data = git_show(PIN_A, "docs/evidence/forge-lab-portable.json")
    add("pin-a-reference-readable", data is not None, "forge-lab-portable.json at pin A")
    portable = json.loads(data)["schedules"]["44100"] if data else None

    base = synth_schedule()
    TAIL = 1024

    # --- structural invariants on synthetic base ---
    div = base["notes"][4]["on"] + 2000  # divergence inside note 4
    m = minimize(base, div, TAIL)
    cut = div + TAIL
    ids_in = [n["note_id"] for n in base["notes"] if n["on"] < cut]
    ids_out = [n["note_id"] for n in m["notes"]]
    add("note-ids-preserved", ids_out == ids_in,
        f"input ids {ids_in} output ids {ids_out}")
    add("notes-after-cut-dropped", all(n["on"] < cut for n in m["notes"]),
        f"cut {cut}, max on {max(n['on'] for n in m['notes'])}")
    crossing = [n for n in base["notes"] if n["on"] < cut < n["off"]]
    if crossing:
        nid = crossing[0]["note_id"]
        out_note = next(n for n in m["notes"] if n["note_id"] == nid)
        add("boundary-note-closed", out_note["off"] == cut,
            f"note {nid} off clamped to {cut}")
    else:
        add("boundary-note-closed", True, "no crossing note in this window")
    add("pedal-state-preserved",
        pedal_state_at(m["sustain"], cut) == pedal_state_at(base["sustain"], cut),
        f"state at cut: {pedal_state_at(base['sustain'], cut)}")
    add("pedal-events-beyond-cut-dropped",
        all(e["frame"] < cut for e in m["sustain"]),
        f"retained {len(m['sustain'])} of {len(base['sustain'])}")
    add("tempo-context-preserved",
        tempo_at(m["transport"], cut) == tempo_at(base["transport"], cut),
        f"tempo at cut {tempo_at(base['transport'], cut)}")
    add("automation-trimmed",
        all(e["frame"] < cut for lane in m["linear_normalized"].values() for e in lane),
        "linear_normalized lanes cut-aligned")
    add("frames-equal-cut", m["frames"] == cut, f"frames {m['frames']}")
    add("input-not-mutated", base["frames"] == 100000 and len(base["notes"]) == 8,
        "pure function")
    m2 = minimize(m, div, TAIL)
    add("idempotent", m2 == m, "minimizing a minimal reproducer is a fixpoint")
    add("monotonic-shrink", len(m["notes"]) <= len(base["notes"]), "event count non-increasing")

    # --- dropped-off validation: mutation survives minimization ---
    bad = drop_off(base, 4)
    div_drop = base["notes"][4]["off"]  # divergence begins at the original off
    mm = minimize(bad, div_drop, TAIL)
    kept = next((n for n in mm["notes"] if n["note_id"] == 4), None)
    ref = minimize(base, div_drop, TAIL)
    ref4 = next((n for n in ref["notes"] if n["note_id"] == 4), None)
    add("dropped-off-mutation-survives",
        kept is not None and ref4 is not None and kept["off"] != ref4["off"],
        f"mutated off {kept['off'] if kept else None} vs reference {ref4['off'] if ref4 else None} — replayable difference preserved")
    add("dropped-off-ids-preserved",
        [n["note_id"] for n in mm["notes"]] == [n["note_id"] for n in ref["notes"]],
        "same IDs in minimized mutated and reference reproducers")

    # --- shifted validation ---
    shifted = shift_event(base, 5, 3000)
    div_shift = shifted["notes"][5]["on"]
    ms = minimize(shifted, div_shift, TAIL)
    k5 = next((n for n in ms["notes"] if n["note_id"] == 5), None)
    rs = minimize(base, div_shift, TAIL)
    r5 = next((n for n in rs["notes"] if n["note_id"] == 5), None)
    add("shifted-mutation-survives",
        k5 is not None and (r5 is None or k5["on"] != r5["on"]),
        f"shifted on {k5['on'] if k5 else None} vs reference {r5['on'] if r5 else 'dropped'}")
    add("shifted-velocity-identity-intact",
        k5 is not None and k5["velocity_midi"] == base["notes"][5]["velocity_midi"]
        and k5["pitch"] == base["notes"][5]["pitch"],
        "pitch/velocity preserved through shift+minimize")

    # --- real pin-A schedule structure conformance ---
    if portable:
        d2 = portable["notes"][5]["on"] + 500
        mp = minimize(portable, d2, TAIL)
        c2 = d2 + TAIL
        ok = (mp["frames"] == c2
              and all(n["on"] < c2 for n in mp["notes"])
              and [n["note_id"] for n in mp["notes"]] ==
                  [n["note_id"] for n in portable["notes"] if n["on"] < c2]
              and tempo_at(mp["transport"], c2) == tempo_at(portable["transport"], c2)
              and pedal_state_at(mp["sustain"], c2) == pedal_state_at(portable["sustain"], c2))
        add("pin-a-portable-conformance", ok,
            f"portable 44100Hz schedule minimized: {len(mp['notes'])} of {len(portable['notes'])} notes retained, "
            f"tempo/pedal context preserved")
        # tick/velocity provenance through real data
        ids = {n["note_id"]: n for n in portable["notes"]}
        prov = all(
            ids[n["note_id"]]["tick"] == n["tick"] and ids[n["note_id"]]["velocity"] == n["velocity"]
            for n in mp["notes"])
        add("pin-a-provenance-intact", prov, "tick/velocity provenance identical for retained notes")

    report = {
        "item": "RE-REPLAY-17",
        "input_pins": {"Z": "5dde374f8c07a78a4105e239e4dd97ac9096633d", "A": PIN_A},
        "render_tail_frames": TAIL,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    failed = [c for c in checks if not c["pass"]]
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
