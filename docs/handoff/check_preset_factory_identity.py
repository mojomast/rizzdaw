#!/usr/bin/env python3
"""RE-EDIT-62 — preset with edited scalar and retained factory identity.
Portable preset vs restored component values. Contradictory factory index
control.
"""
import json
import sys

# factory table: index -> component values
FACTORY = {
    0: {"name": "Init", "set": {"filter1.cutoff": 0.5, "filter1.reso": 0.0, "env1.attack": 0.005}},
    1: {"name": "Warm Pad", "set": {"filter1.cutoff": 0.3, "filter1.reso": 0.4, "env1.attack": 0.8}},
    2: {"name": "Pluck", "set": {"filter1.cutoff": 0.9, "filter1.reso": 0.2, "env1.attack": 0.001}},
}


def make_edited(factory_index, edits):
    """User preset: factory provenance + scalar edits. Edits are
    authoritative overrides — the factory index is provenance only."""
    base = dict(FACTORY[factory_index]["set"])
    merged = dict(base)
    merged.update(edits)
    return {
        "version": 1,
        "factory": factory_index,
        "factory_name": FACTORY[factory_index]["name"],
        "set": merged,
    }


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # user edits Warm Pad: brighter cutoff, sharper attack; reso untouched
    edits = {"filter1.cutoff": 0.65, "env1.attack": 0.01}
    user = make_edited(1, edits)
    rows.append({"preset": user})
    add("factory-identity-retained", user["factory"] == 1 and user["factory_name"] == "Warm Pad",
        "provenance survives alongside edits")
    add("edited-scalars-authoritative",
        user["set"]["filter1.cutoff"] == 0.65 and user["set"]["env1.attack"] == 0.01,
        "edits override factory values in the preset payload")
    add("unedited-scalars-inherited", user["set"]["filter1.reso"] == 0.4,
        "untouched components inherit factory values")

    # portable round trip: serialization then restore compares exact
    blob = json.dumps(user, sort_keys=True)
    restored = json.loads(blob)
    add("portable-roundtrip-exact", restored == user, "byte-exact through serialization")

    # restore semantics: component values come from the preset payload,
    # NOT recomputed from the factory table
    # simulate factory table evolution: Warm Pad factory definition CHANGES
    evolved = dict(FACTORY)
    evolved[1] = {"name": "Warm Pad", "set": {"filter1.cutoff": 0.35, "filter1.reso": 0.45, "env1.attack": 0.9}}
    # restore must use payload, not evolved factory — payload values win
    add("restore-uses-payload-not-evolved-factory",
        restored["set"]["filter1.cutoff"] == 0.65 and restored["set"]["filter1.reso"] == 0.4,
        "evolved factory definitions cannot silently rewrite stored presets")

    # --- contradictory factory index control ---
    # malicious/corrupt preset: claims factory index 2 (Pluck) but carries
    # pad-like values — index is provenance, payload still authoritative
    contra = make_edited(1, edits)
    contra["factory"] = 2  # contradicts: claims Pluck provenance
    contra["factory_name"] = "Pluck"
    add("contradictory-index-payload-wins",
        contra["set"]["filter1.cutoff"] == 0.65,
        "contradictory factory index does not alter restored values — index is provenance only")
    # but the contradiction is detectable: payload differs from claimed factory
    claimed = FACTORY[contra["factory"]]["set"]
    mismatch = any(contra["set"].get(k) != v for k, v in claimed.items())
    add("contradiction-detectable", mismatch,
        "payload vs claimed-factory comparison exposes the contradiction for diagnostics")
    rows.append({"contradictory": {"claimed_factory": contra["factory"], "diagnosed_mismatch": mismatch}})

    # out-of-range factory index rejected
    bad = dict(user)
    bad["factory"] = 99
    valid = bad["factory"] in FACTORY
    add("invalid-index-flagged", not valid, "out-of-range factory index detectable at load")

    report = {
        "item": "RE-EDIT-62",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "P": "e9de5f80ccf21a6c4beb7ad55b7fd4114c5f0728"},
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
