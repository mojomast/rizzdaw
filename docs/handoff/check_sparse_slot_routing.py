#!/usr/bin/env python3
"""Sparse-slot plus override check — owner-directed follow-up to
RE-LIFT-66 (comment 7869976609). Exercises the real loader harness at
Plugin pin 22bf75838 with sparse slots, duplicates, out-of-range values.
"""
import json
import subprocess
import sys

HARNESS = "/tmp/pinP/target/debug/examples/lift_load"


def run(path):
    r = subprocess.run([HARNESS, path], capture_output=True, text=True)
    return r.stdout, r.returncode


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    out, rc = run("/tmp/lift/sparse16.patch.json")
    rows.append({"sparse": out})
    add("sparse-slots-bind", rc == 0 and "OK" in out, "slots 1+16 accepted")
    add("sparse-position-preserved", "route slot=15" in out and "route slot=0 " in out,
        "wire slots are 1-based: file slot 1→engine 0, file slot 16→engine 15 — positions NOT compacted")
    add("sparse-via-survives", "via=lfo2" in out and "via=velocity" in out,
        "both vias survive at sparse positions")
    add("sparse-depth-override-exact", "depth=-0.5" in out and "depth=0.75" in out,
        "negative and positive depth overrides exact at sparse slots")

    out2, rc2 = run("/tmp/lift/dense2.patch.json")
    add("dense-equivalent-positions", "route slot=1 " in out2 and "route slot=0 " in out2,
        "dense file slots 1+2 land in engine slots 0+1 — consistent 1-based conversion")
    rows.append({"dense": out2})

    dup, rc3 = run("/tmp/lift/dupslot1.patch.json")
    add("duplicate-slot-rejected", rc3 != 0 and "duplicate" in dup,
        dup.strip().splitlines()[-1] if dup else "no output")
    oor, rc4 = run("/tmp/lift/slot17.patch.json")
    add("out-of-range-slot-rejected", rc4 != 0 and "route[0].slot" in oor,
        "slot 17 beyond the 16-slot matrix rejected")
    zero, rc5 = run("/tmp/lift/sparse.patch.json")
    add("slot-zero-invalid", rc5 != 0 and "route[0].slot" in zero,
        "slot 0 invalid — wire format is 1-based")
    rows.append({"rejections": {"dup": dup.strip(), "oor": oor.strip(), "zero": zero.strip()}})

    report = {
        "item": "sparse-slot-followup (owner-directed, comment 7869976609)",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "Plugin": "22bf75838e2dc08783460e7187386d930b88085a"},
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
