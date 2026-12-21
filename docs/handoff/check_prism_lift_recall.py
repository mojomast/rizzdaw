#!/usr/bin/env python3
"""RE-LIFT-66 — real-loader recall verification for prism/prism-lift patch
JSONs from 8dfa64becb through the Plugin-pin forge_patch loader built at
22bf75838. Parses the harness output and checks oscillator base, via and
depth against the saved wire values.
"""
import json
import subprocess
import sys

HARNESS = "/tmp/pinP/target/debug/examples/lift_load"
PATCHES = {"prism": "/tmp/lift/prism.patch.json", "prism-lift": "/tmp/lift/prism-lift.patch.json"}


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    r = subprocess.run([HARNESS] + list(PATCHES.values()), capture_output=True, text=True)
    add("harness-exit-clean", r.returncode == 0, f"rc={r.returncode}")
    out = r.stdout
    rows.append({"harness_output": out})

    add("both-patches-bind", out.count("OK") == 2 and "ERROR" not in out,
        "both patch files accepted by the real loader")

    # oscillator base exactness — wire values survive recall
    expectations = {
        "prism": {"level": "level=0.39", "pos": "pos=0.28"},
        "prism-lift": {"level": "level=0.515", "pos": "pos=0.28"},
    }
    sections = out.split("PATCH ")
    for name, exp in expectations.items():
        sec = next((s for s in sections if s.startswith(PATCHES[name])), "")
        add(f"{name}-osc1-level-exact", exp["level"] in sec and "osc1" in sec,
            f"{exp['level']} in recall output")
        add(f"{name}-osc1-pos-exact", exp["pos"] in sec, f"{exp['pos']} exact")

    # osc2 expansion: detune wire 0.065 -> 6.5 cents through the real loader
    add("detune-expansion-canonical", "detune=6.5" in out,
        "osc2.detune 0.065 normalized -> 6.5 cents (x100 expansion)")

    # via survival: velocity via present on lfo1 routes
    add("via-velocity-survives", out.count("via=velocity") == 7,
        "all seven via=velocity routes retain via through recall")
    # depths exact including negative and self-via
    for d in ("depth=0.24", "depth=0.68", "depth=0.23", "depth=-0.25", "depth=0.125"):
        add(f"depth-{d}-exact", d in out, d)
    # negative depth and self-via only in lift
    lift_sec = sections[-1]
    add("lift-negative-depth", "depth=-0.25" in lift_sec, "negative depth recall in prism-lift")
    add("lift-self-via", "source=velocity via=velocity" in lift_sec,
        "velocity-via-velocity self modulation survives")

    report = {
        "item": "RE-LIFT-66",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a",
                       "Plugin": "22bf75838e2dc08783460e7187386d930b88085a",
                       "patches_from": "8dfa64becb4b65a5ab81d770f275d03ff6f7ae93"},
        "harness": "crates/rizz-engine/examples/lift_load.rs built at pin 22bf75838 (worktree /tmp/pinP)",
        "rows": rows,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out2 = sys.argv[sys.argv.index("--json") + 1]
        with open(out2, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
