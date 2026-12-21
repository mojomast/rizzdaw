#!/usr/bin/env python3
"""RE-DEPTH-106 — matrix.N.depth vs route[N].depth precedence through the
REAL forge_patch consumer (lift_load harness, pin 0b91a25b).
"""
import json
import os
import subprocess
import sys

HARNESS = "/tmp/pinP/target/debug/examples/lift_load"
FIXTURES = "/tmp/depth106"


def run(path):
    r = subprocess.run([HARNESS, path], capture_output=True, text=True)
    return r.returncode, r.stdout


def routes(out):
    out_r = {}
    for line in out.splitlines():
        if line.startswith("route slot="):
            parts = dict(p.split("=", 1) for p in line.split()[1:])
            out_r[int(parts["slot"])] = {
                "source": parts["source"],
                "via": parts["via"],
                "depth": float(parts["depth"]),
            }
    return out_r


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # 1. route-only depth survives exactly
    rc, out = run(f"{FIXTURES}/route-only.patch.json")
    r = routes(out)
    add("route-only-depth-exact", rc == 0 and r.get(0, {}).get("depth") == 0.5,
        f"route depth 0.5 exact through real loader — got {r.get(0)}")

    # 2. matrix-only normalized conversion: 0.75 -> 2*0.75-1 = 0.5
    rc, out = run(f"{FIXTURES}/matrix-only.patch.json")
    r = routes(out)
    add("matrix-depth-normalized-conversion", rc == 0 and abs(r.get(0, {}).get("depth", 0) - 0.5) < 1e-6,
        f"matrix.1.depth 0.75 (normalized) -> signed 0.5 — got {r.get(0, {}).get('depth')}")

    # 3. BOTH present: matrix.N.depth wins over route[N].depth
    rc, out = run(f"{FIXTURES}/both.patch.json")
    r = routes(out)
    add("matrix-wins-over-route", rc == 0 and abs(r.get(0, {}).get("depth", 0) - 1.0) < 1e-6,
        f"route depth -0.8 + matrix.1.depth 1.0 -> depth 1.0: MATRIX WINS — got {r.get(0, {}).get('depth')}")

    # 4. sparse slots 1/5/16 -> engine 0/4/15, depths exact incl negative
    rc, out = run(f"{FIXTURES}/sparse.patch.json")
    r = routes(out)
    ok = (r.get(0, {}).get("depth") == 0.25 and r.get(4, {}).get("depth") == -0.5
          and r.get(15, {}).get("depth") == 1.0 and len(r) == 3)
    add("sparse-slots-exact", rc == 0 and ok,
        f"wire slots 1/5/16 -> engine 0/4/15 depths 0.25/-0.5/1.0 — got {r}")

    # 5. matrix depth on a slot with NO route is rejected
    rc, out = run(f"{FIXTURES}/matrix-empty-slot.patch.json")
    add("matrix-empty-slot-rejected", rc != 0 and "matrix.1.depth" in out,
        "matrix depth without a route in that slot: named error, never silent")

    # 6. out-of-range route depth rejected
    rc, out = run(f"{FIXTURES}/depth-out-of-range.patch.json")
    add("depth-out-of-range-rejected", rc != 0 and "route[0].depth" in out,
        "depth 1.5 rejected with route[0].depth diagnostic")

    report = {
        "item": "RE-DEPTH-106",
        "pin": "0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f",
        "consumer": "real forge_patch::RecipeBanks::bind via lift_load harness",
        "precedence": "matrix.N.depth WINS over route[N].depth (set scalars applied after routes); matrix depths are normalized 0..1 -> signed 2x-1",
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
        "scope_note": "loader-consumer verified; CLI->Studio->render chain and serialization inverse not exercised in this check",
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 0 if all(c["pass"] for c in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
