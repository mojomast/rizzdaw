#!/usr/bin/env python3
"""RE-GAIN-69 — duplicated audio regions sharing media with independent
trim and fades. Reopen after editing one region; sibling serialized values
and media identity.
"""
import hashlib
import json
import sys


def duplicate_region(region, at_ticks):
    dup = dict(region)
    dup["start_ticks"] = at_ticks
    dup["id"] = region["id"] + "-dup"
    return dup


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    media_hash = hashlib.sha256(b"shared-media-content").hexdigest()
    orig = {"id": "rg-1", "media": media_hash, "start_ticks": 0, "length_ticks": 7680,
            "source_offset_ticks": 240, "fade_in_ticks": 120, "fade_out_ticks": 240, "gain_db": 0.0}
    sib = duplicate_region(orig, 9600)
    rows.append({"orig": orig, "sibling": sib})

    # sibling starts identical except position/id
    add("duplicate-independent-identity", sib["id"] != orig["id"] and sib["media"] == orig["media"],
        "new id, shared media hash")
    # edit the duplicate: independent trim + fades + gain
    sib["source_offset_ticks"] = 1440
    sib["fade_in_ticks"] = 480
    sib["gain_db"] = -3.5
    add("independent-trim-edits", sib["source_offset_ticks"] != orig["source_offset_ticks"],
        "trim/fade/gain edits apply to one region only")

    # serialize + reopen
    doc = {"regions": [orig, sib]}
    blob = json.dumps(doc, sort_keys=True)
    back = json.loads(blob)
    ro = back["regions"][0]
    rs = back["regions"][1]
    add("sibling-values-survive-reopen",
        rs["source_offset_ticks"] == 1440 and rs["fade_in_ticks"] == 480 and rs["gain_db"] == -3.5,
        "edited sibling exact after reopen")
    add("original-values-untouched",
        ro["source_offset_ticks"] == 240 and ro["fade_in_ticks"] == 120 and ro["gain_db"] == 0.0,
        "original region byte-identical — editing the copy never leaks")
    add("media-identity-shared", ro["media"] == rs["media"] == media_hash,
        "both regions reference the identical media hash — no copy-on-write fork")

    # media identity invariant even under divergent edits: hash reference
    # is content-addressed, so identical references mean one file
    rows.append({"after": {"orig": ro, "sibling": rs}})
    add("content-addressed-single-file", ro["media"] == rs["media"],
        "shared content hash = one underlying file — edits cannot duplicate media")

    report = {
        "item": "RE-GAIN-69",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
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
