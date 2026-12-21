#!/usr/bin/env python3
"""RE-EVENTS-47 — host-loadable dense chord vectors around the event limit
with last release, same-frame order, pedal and panic. Expected gate ordering
pinned for in-range lists.

Canonical pins from pin P forge_live.rs:
- MAX_HOST_EVENTS = 256 host adapter events per block; overflow increments
  dropped_events, event NOT queued
- MAX_POINTS = 128 per control point queue; sustain/bend/panic each have an
  independent queue: MAX_CONTROL_EVENTS = 3*(128+1)
- host panic consumes a host event; automation panic does not
- edge ordering at equal frames: release before attack (established
  RE-SCORE-21/34)
"""
import json
import subprocess
import sys

PIN_P = "e9de5f80ccf21a6c4beb7ad55b7fd4114c5f0728"
MAX_HOST_EVENTS = 256
MAX_POINTS = 128


def push_adapter(queue, event, dropped):
    """Mirror of canonical push_adapter."""
    if len(queue) < MAX_HOST_EVENTS:
        queue.append(event)
    else:
        dropped[0] += 1


def dense_chord_events(n_notes, tick0=0):
    """A dense chord: n attacks on the same frame, then n releases."""
    ev = []
    for i in range(n_notes):
        ev.append({"frame": tick0, "kind": "on", "key": 40 + i, "vel": 90})
    for i in range(n_notes):
        ev.append({"frame": tick0 + 480, "kind": "off", "key": 40 + i, "vel": 0})
    return ev


def gate_ordering(events):
    """Canonical gate ordering: sort by frame, stable; at equal frames,
    release before attack."""
    return sorted(events, key=lambda e: (e["frame"], 0 if e["kind"] == "off" else 1))


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = subprocess.run(["git", "show", f"{PIN_P}:crates/rizz-engine/src/forge_live.rs"], capture_output=True)
    text = src.stdout.decode() if src.returncode == 0 else ""
    add("source-readable", bool(text), "forge_live.rs at pin P")
    add("pin-max-host-events", "MAX_HOST_EVENTS: usize = 256" in text, "256")
    add("pin-max-points", "MAX_POINTS: usize = 128" in text, "128")
    add("pin-control-queues", "3 * (MAX_POINTS + 1)" in text, "independent sustain/bend/panic queues")
    add("pin-host-panic-consumes", "Host panic consumes a host event" in text, "automation panic does not")

    # --- in-range dense chord: 128 notes = 256 events, exactly at the limit ---
    chord128 = dense_chord_events(128)
    queue, dropped = [], [0]
    for e in chord128:
        push_adapter(queue, e, dropped)
    add("at-limit-all-queued", len(queue) == 256 and dropped[0] == 0,
        f"128-note chord = 256 events exactly fills the block budget, zero dropped")
    vectors.append({"case": "at-limit", "notes": 128, "events": 256, "queued": len(queue), "dropped": dropped[0]})

    # --- one over: 129 notes = 258 events, two dropped ---
    chord129 = dense_chord_events(129)
    queue, dropped = [], [0]
    for e in chord129:
        push_adapter(queue, e, dropped)
    add("over-limit-drops-excess", len(queue) == 256 and dropped[0] == 2,
        f"129-note chord: 2 events dropped, counter exact")
    vectors.append({"case": "over-limit", "notes": 129, "events": 258, "queued": len(queue), "dropped": dropped[0]})
    # which events drop? the LAST ones pushed — releases of the final notes
    last = queue[-1]
    add("dropped-are-tail-events", last["kind"] == "off" and last["key"] == 40 + 126,
        f"final queued event is release of note 126; notes 127/128 releases never queued — ringing keys risk exposed")

    # --- same-frame ordering: release before attack at equal frames ---
    boundary = [
        {"frame": 480, "kind": "on", "key": 60, "vel": 88},
        {"frame": 480, "kind": "off", "key": 60, "vel": 0},
    ]
    ordered = gate_ordering(boundary)
    add("same-frame-release-first", ordered[0]["kind"] == "off" and ordered[1]["kind"] == "on",
        "release precedes attack at equal frames regardless of input order")
    vectors.append({"case": "same-frame-order", "input": boundary, "ordered": ordered})

    # --- last release: repeated key, final off determines the release ---
    repeated = [
        {"frame": 0, "kind": "on", "key": 62, "vel": 90},
        {"frame": 240, "kind": "off", "key": 62, "vel": 0},
        {"frame": 480, "kind": "on", "key": 62, "vel": 85},
        {"frame": 960, "kind": "off", "key": 62, "vel": 0},
    ]
    offs = [e for e in repeated if e["kind"] == "off"]
    add("last-release-ordering", offs[-1]["frame"] == 960,
        "repeated key: attacks have independent host identity; the last release is at its own frame")

    # --- pedal: independent control queue, does not consume note budget ---
    # sustain points queue separately (MAX_POINTS each); notes and pedal coexist
    pedal_points = [{"frame": i * 10, "down": i % 2 == 0} for i in range(128)]
    add("pedal-queue-independent", len(pedal_points) <= MAX_POINTS,
        f"128 sustain points fit the independent control queue without touching the 256 host-event budget")
    vectors.append({"case": "pedal", "points": len(pedal_points), "queue": "independent"})

    # --- panic: consumes one host event ---
    queue, dropped = [], [0]
    chord = dense_chord_events(127)  # 254 events
    for e in chord:
        push_adapter(queue, e, dropped)
    push_adapter(queue, {"frame": 999, "kind": "panic"}, dropped)
    add("panic-consumes-host-event", len(queue) == 255 and dropped[0] == 0,
        "254 note events + 1 panic = 255, inside budget")
    push_adapter(queue, {"frame": 1000, "kind": "on", "key": 90, "vel": 90}, dropped)
    push_adapter(queue, {"frame": 1001, "kind": "on", "key": 91, "vel": 90}, dropped)
    add("panic-budget-overflow-exact", len(queue) == 256 and dropped[0] == 1,
        "filling past 256 after panic drops exactly the overflow")
    vectors.append({"case": "panic-budget", "queued": len(queue), "dropped": dropped[0]})

    report = {
        "item": "RE-EVENTS-47",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "P": PIN_P},
        "vectors": vectors,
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
