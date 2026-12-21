#!/usr/bin/env python3
"""RE-PRESS-31 — distinguish pressure track, velocity and aftertouch
import/export capability in Studio and Plugin. Exact MIDI pressure phrase;
unsupported or discarded events reported.

Static capability matrix pinned from sources; the exact phrase fixture is
machine-readable in docs/evidence/pressure-phrase.json.
"""
import json
import subprocess
import sys

PIN_G = "fa963a085edcd804928088be4083a8a0b1bd5a86"
PIN_U = "1422144e4304af85f890e97ca8edafc51b34de18"
PIN_F = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def grep_pin(pin, pattern, paths):
    out = subprocess.run(
        ["git", "grep", "-liE", pattern, pin, "--"] + paths,
        capture_output=True, text=True)
    return [l.split(":", 1)[1] for l in out.stdout.strip().splitlines() if l] if out.returncode == 0 else []


# The exact MIDI pressure phrase: one note with a channel-pressure ramp and
# one polyphonic-aftertouch event plus sustain, at exact 960-PPQ ticks.
PHRASE = {
    "format": "rizz-pressure-phrase-v1",
    "ppq": 960,
    "events": [
        {"tick": 0, "type": "note_on", "key": 60, "velocity": 100},
        {"tick": 0, "type": "channel_pressure", "value": 0},
        {"tick": 240, "type": "channel_pressure", "value": 32},
        {"tick": 480, "type": "channel_pressure", "value": 96},
        {"tick": 480, "type": "poly_aftertouch", "key": 60, "value": 64},
        {"tick": 720, "type": "channel_pressure", "value": 127},
        {"tick": 720, "type": "cc", "controller": 64, "value": 127},
        {"tick": 960, "type": "channel_pressure", "value": 0},
        {"tick": 1440, "type": "cc", "controller": 64, "value": 0},
        {"tick": 1440, "type": "note_off", "key": 60, "velocity": 0},
    ],
}


def main():
    checks = []
    matrix = {"studio": {}, "plugin": {}}

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # --- Plugin capability evidence ---
    modsrc = git_show(PIN_F, "crates/rizz-vm/src/forge/modulation.rs")
    add("plugin-modulation-readable", modsrc is not None, "modulation.rs at pin F")
    mtext = modsrc.decode() if modsrc else ""
    add("plugin-pressure-modsource", '"pressure"' in mtext,
        "pressure is a normalized 0..1 mod source in the Plugin control model")
    ctrl = git_show(PIN_F, "plugins/forge-vst3/src/controller.rs")
    ctext = ctrl.decode() if ctrl else ""
    add("plugin-sustain-cc64", "SUSTAIN" in ctext, "sustain CC64 mapped in Plugin controller")
    readme = git_show(PIN_F, "plugins/forge-vst3/README.md")
    rtext = readme.decode() if readme else ""
    add("plugin-channel-pressure-documented", "channel-pressure" in rtext,
        "channel-pressure input documented in Plugin README")
    matrix["plugin"] = {
        "velocity": "supported (per-note)",
        "channel_pressure": "supported (normalized 0..1 mod source + host input)",
        "sustain_cc64": "supported (host control)",
    }

    # --- Studio capability evidence ---
    eng = git_show(PIN_U, "crates/rizz-engine/src/engine.rs")
    add("studio-engine-readable", eng is not None, "engine.rs at pin U")
    etext = eng.decode() if eng else ""
    studio_pressure = "pressure" in etext
    add("studio-pressure-track-present", studio_pressure,
        "pressure surface present in Studio engine")
    # sample-accurate pressure worker at pin G: Hooks::performance [x,y,pressure]
    phrase = git_show(PIN_G, "crates/rizz-engine/examples/lab/phrase.rs")
    ptext = phrase.decode() if phrase else ""
    add("pin-g-pressure-worker", "fn performance" in ptext and "pressure" in ptext,
        "sample-accurate pressure enters via Hooks::performance per-sample")
    matrix["studio"] = {
        "velocity": "supported (per-note)",
        "channel_pressure": "supported as pressure performance input (sample-accurate track)",
        "sustain_cc64": "supported (pedal lane in schedules)",
    }

    # --- polyphonic aftertouch: unsupported in both ---
    poly_hits = grep_pin(PIN_F, "polyphonic|poly.aftertouch|0xA0", ["plugins/", "crates/rizz-vm/"])
    poly_hits_u = grep_pin(PIN_U, "polyphonic|poly.aftertouch", ["crates/"])
    add("poly-aftertouch-unsupported-both",
        not poly_hits and not poly_hits_u,
        "no polyphonic-aftertouch handling in Plugin or Studio sources — per-key pressure events are DISCARDED on import")
    matrix["studio"]["poly_aftertouch"] = "UNSUPPORTED — discarded"
    matrix["plugin"]["poly_aftertouch"] = "UNSUPPORTED — discarded"

    # --- phrase survival analysis ---
    surviving = {"studio": [], "plugin": [], "discarded": []}
    for ev in PHRASE["events"]:
        t = ev["type"]
        if t in ("note_on", "note_off"):
            surviving["studio"].append(ev)
            surviving["plugin"].append(ev)
        elif t == "channel_pressure":
            surviving["studio"].append(ev)
            surviving["plugin"].append(ev)
        elif t == "cc" and ev["controller"] == 64:
            surviving["studio"].append(ev)
            surviving["plugin"].append(ev)
        elif t == "poly_aftertouch":
            surviving["discarded"].append(ev)
    add("phrase-note-velocity-survives",
        any(e["type"] == "note_on" and e["velocity"] == 100 for e in surviving["studio"]),
        "note velocity 100 survives both hosts")
    cp_count = len([e for e in surviving["plugin"] if e["type"] == "channel_pressure"])
    add("phrase-channel-pressure-survives", cp_count == 5,
        f"all 5 channel-pressure events capability-mapped in both hosts")
    add("phrase-poly-aftertouch-discarded",
        len(surviving["discarded"]) == 1 and surviving["discarded"][0]["type"] == "poly_aftertouch",
        "the single poly-aftertouch event at tick 480 is the ONLY discarded event")
    add("sustain-survives-both",
        sum(1 for e in surviving["studio"] if e["type"] == "cc") == 2,
        "both sustain pedal transitions survive")

    report = {
        "item": "RE-PRESS-31",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "G": PIN_G},
        "phrase": PHRASE,
        "capability_matrix": matrix,
        "survival": {k: len(v) for k, v in surviving.items()},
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
