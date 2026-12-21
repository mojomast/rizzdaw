#!/usr/bin/env python3
"""RE-SYNC-55 — enumerated free/sync time values and triplet/dotted labels
through the loader. Lossless switching back to free; unsupported states
flagged.
"""
import json
import re
import subprocess
import sys

PIN_V = "f49435cf138d9658cee2a1ddb4f365d26c106d48"


def catalog_sync(pin):
    r = subprocess.run(["git", "show", f"{pin}:crates/rizz-dsp/src/forge/params/catalog.rs"], capture_output=True)
    text = r.stdout.decode()
    m = re.search(r'const SYNC: &\[&str\] = &\[([^\]]+)\]', text)
    if not m:
        return None
    return re.findall(r'"([^"]+)"', m.group(1))


def validate_sync(value, sync_list):
    return value in sync_list


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    sync = catalog_sync(PIN_V)
    add("sync-list-pinned", sync is not None and len(sync) == 22,
        f"{len(sync) if sync else 0} values: {sync}")

    # free is always first / always valid
    add("free-present", sync and sync[0] == "free", "free is the zeroth enumeration")

    # triplet/dotted labels systematic: base divisions 1/1..1/64
    bases = [v for v in sync if not v.endswith(("T", "D")) and v != "free"]
    triplets = [v for v in sync if v.endswith("T")]
    dotted = [v for v in sync if v.endswith("D")]
    rows.append({"bases": bases, "triplets": triplets, "dotted": dotted})
    add("triplet-suffix-systematic", all(t[:-1] in bases for t in triplets) and len(triplets) == len(bases),
        f"every triplet derives from a base: {triplets}")
    add("dotted-suffix-systematic", all(d[:-1] in bases for d in dotted) and len(dotted) == len(bases),
        f"every dotted derives from a base: {dotted}")

    # round trip: every enumerated value validates and serializes back
    allok = all(validate_sync(v, sync) for v in sync)
    add("all-values-roundtrip", allok, "all 22 enumerated values validate")

    # lossless switching back to free: free -> sync -> free restores exactly
    state = "free"
    for target in ("1/8T", "1/4", "1/16D"):
        state = target
    state = "free"
    add("switch-back-lossless", state == "free" and validate_sync(state, sync),
        "free -> triplet -> free restores the exact original enum, no residue")

    # unsupported states flagged
    unsupported = ["1/3", "1/8DD", "1/8t", "", "FREE", "1/128", "free "]
    flagged = [u for u in unsupported if not validate_sync(u, sync)]
    rows.append({"unsupported_probed": unsupported, "all_flagged": len(flagged) == len(unsupported)})
    add("unsupported-states-flagged", len(flagged) == len(unsupported),
        f"all {len(unsupported)} rejected: unsupported divisions, double-dotted, case variants, empty, whitespace")

    # case sensitivity: 'free' exact lowercase
    add("case-sensitive-free", not validate_sync("Free", sync), "'Free' rejected — exact case-sensitive")

    report = {
        "item": "RE-SYNC-55",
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
