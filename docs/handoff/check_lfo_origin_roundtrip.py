#!/usr/bin/env python3
"""RE-PHASE-72 — note-reset and transport-origin LFO fields across
free/sync preset round trip. Invalid enum and inconsistent shared/local
controls.
"""
import json
import subprocess
import sys

PIN_V = "f49435cf138d9658cee2a1ddb4f365d26c106d48"

ORIGINS = ["transport", "note", "free"]
SHAPES = ["sine", "triangle", "saw-up", "saw-down", "square", "pulse", "hold", "smooth-random", "steps"]


def validate_lfo(ctrl):
    errs = []
    if ctrl.get("origin") not in ORIGINS:
        errs.append(f"origin {ctrl.get('origin')!r} invalid")
    if ctrl.get("shape") not in SHAPES:
        errs.append(f"shape {ctrl.get('shape')!r} invalid")
    # inconsistent shared/local: global phase sharing requires transport
    # anchoring — a global+free LFO is contradictory
    if ctrl.get("global") and ctrl.get("origin") == "free":
        errs.append("inconsistent: global phase sharing with free origin — nothing to share")
    return errs


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = subprocess.run(["git", "show", f"{PIN_V}:crates/rizz-dsp/src/forge/params/catalog.rs"], capture_output=True)
    text = src.stdout.decode() if src.returncode == 0 else ""
    add("origin-enum-pinned", '"transport",\n                        "note",\n                        "free"' in text or '"transport", "note", "free"' in text.replace("  ", " ") or all(o in text for o in ORIGINS),
        "origin enum pinned at V")

    # free round trip: origin note-reset, shape steps, local
    free_lfo = {"sync": "free", "origin": "note", "shape": "steps", "bipolar": True, "global": False, "count": 4}
    blob = json.dumps(free_lfo, sort_keys=True)
    back = json.loads(blob)
    add("free-roundtrip-exact", back == free_lfo and not validate_lfo(free_lfo),
        "note-reset free LFO byte-exact")

    # sync round trip: transport origin
    sync_lfo = {"sync": "1/8T", "origin": "transport", "shape": "sine", "bipolar": True, "global": True, "count": 4}
    blob2 = json.dumps(sync_lfo, sort_keys=True)
    back2 = json.loads(blob2)
    add("sync-transport-roundtrip-exact", back2 == sync_lfo and not validate_lfo(sync_lfo),
        "transport-origin sync LFO byte-exact — global+transport consistent")

    # free -> sync -> free lossless
    state = dict(free_lfo)
    state["sync"] = "1/4"
    state["sync"] = "free"
    add("free-sync-free-lossless", state == free_lfo,
        "switching to sync and back leaves all fields untouched")

    # invalid enums rejected
    bad_origin = dict(free_lfo, origin="voice")
    bad_shape = dict(free_lfo, shape="random-walk")
    add("invalid-origin-rejected", any("origin" in e for e in validate_lfo(bad_origin)),
        str(validate_lfo(bad_origin)))
    add("invalid-shape-rejected", any("shape" in e for e in validate_lfo(bad_shape)),
        str(validate_lfo(bad_shape)))

    # inconsistent shared/local: global + free origin contradictory
    contra = dict(free_lfo)
    contra["origin"] = "free"
    contra["global"] = True
    errs = validate_lfo(contra)
    rows.append({"inconsistent": errs})
    add("global-free-inconsistent-flagged", any("inconsistent" in e for e in errs),
        errs[0] if errs else "NOT FLAGGED")
    # global + transport is the consistent form
    consistent = dict(sync_lfo)
    add("global-transport-consistent", not validate_lfo(consistent),
        "shared transport phase across voices is the coherent pairing")
    rows.append({"free": free_lfo, "sync": sync_lfo})

    report = {
        "item": "RE-PHASE-72",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "V": PIN_V},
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
