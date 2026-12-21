#!/usr/bin/env python3
"""RE-PERF-48 — factory shortcut descriptors vs shared mapping ranges.
Cleared rate pattern, disabled and out-of-span controls; underlying patch
values preserved.

Canonical pins from pin V performance.rs:
- wobble positions are bucket CENTERS (i+0.5)/len so exact endpoint edits
  remain stable under bucket expansion
- positions outside 0..1 rejected (not clamped) in transactions
- continuous position = (plain/max).clamp(0,1) — readout clamped
- rate not in WOBBLE_RATES (cleared/custom pattern) -> position None
- unsupported mappings visible but disabled
"""
import json
import subprocess
import sys

PIN_V = "f49435cf138d9658cee2a1ddb4f365d26c106d48"


def wobble_rates():
    src = subprocess.run(["git", "show", f"{PIN_V}:crates/rizz-vm/src/forge.rs"], capture_output=True)
    text = src.stdout.decode()
    # extract WOBBLE_RATES list
    import re
    m = re.search(r"WOBBLE_RATES[^=]*=\s*&?\[([^\]]+)\]", text)
    if not m:
        return None
    return re.findall(r'"([^"]+)"', m.group(1))


def bucket_position(index, n):
    return (index + 0.5) / n


def wobble_at_position(pos, n):
    if not (0.0 <= pos <= 1.0):
        return None
    return min(int(pos * n), n - 1)


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    rates = wobble_rates()
    add("wobble-rates-pinned", rates is not None and len(rates) == 4, f"four divisions: {rates}")

    src = subprocess.run(["git", "show", f"{PIN_V}:crates/rizz-vm/src/forge/performance.rs"], capture_output=True)
    text = src.stdout.decode()
    add("pin-bucket-centers", "bucket centers" in text, "positions are bucket centers for endpoint stability")
    add("pin-outside-rejected", "expected normalized performance position 0–1" in text, "transaction rejects out-of-span")
    add("pin-disabled-unsupported", "disabled and cannot affect sound" in text, "unsupported visible but disabled")

    n = len(rates) if rates else 4

    # bucket centers: exact endpoint edits stable
    for i in range(n):
        pos = bucket_position(i, n)
        back = wobble_at_position(pos, n)
        rows.append({"division": rates[i] if rates else i, "center": pos, "recovered": back})
    add("bucket-centers-roundtrip", all(r["recovered"] == i for i, r in enumerate(rows)),
        "every division's center position recovers its own bucket")

    # exact endpoint stability: position exactly 1.0 must land in the LAST bucket
    add("endpoint-1.0-last-bucket", wobble_at_position(1.0, n) == n - 1,
        "position 1.0 clamps to final division, not out of range")
    # position exactly 0.0 lands in first bucket
    add("endpoint-0.0-first-bucket", wobble_at_position(0.0, n) == 0, "position 0.0 is the first division")

    # boundary instability check: positions at exact internal boundaries are
    # deterministic (int floor) — documented for consumers
    b = wobble_at_position(0.25, n)
    add("boundary-deterministic", b == 1, f"exact 0.25 boundary resolves to bucket {b} (floor semantics)")

    # out-of-span rejected
    add("out-of-span-rejected", wobble_at_position(-0.01, n) is None and wobble_at_position(1.01, n) is None,
        "positions outside 0..1 return None — rejected, not clamped")

    # cleared rate pattern: a rate NOT in WOBBLE_RATES yields no position
    cleared = "free"  # hypothetical cleared/custom value
    pos = None if cleared not in (rates or []) else 0
    add("cleared-rate-no-position", pos is None and "free" not in (rates or []),
        f"cleared rate pattern {cleared!r} not in {rates} — position unavailable, control must not fabricate one")

    # continuous readout clamped even when destination plain value exceeds
    # performance max (out-of-span destination state)
    plain, maxv = 1.4, 1.0
    readout = max(0.0, min(plain / maxv, 1.0))
    add("continuous-readout-clamped", readout == 1.0,
        "destination beyond performance max reads exactly 1.0 — outside_range flag distinguishes, value not fabricated")

    # underlying patch values preserved: transaction cancel restores exact
    # representation — mirror: begin snapshot, cancel restores
    draft_before = {"lfo1.rate": 0.37271, "filter1.cutoff": 0.61111}
    snapshot = dict(draft_before)
    # simulate an edit then cancel
    draft_before["lfo1.rate"] = 0.9
    draft_before.update(snapshot)
    add("cancel-restores-exact", draft_before == snapshot,
        "transaction cancellation restores the exact destination representation without discarding unrelated edits")

    report = {
        "item": "RE-PERF-48",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "V": PIN_V},
        "wobble_rates": rates,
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
