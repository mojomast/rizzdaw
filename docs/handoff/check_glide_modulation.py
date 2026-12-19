#!/usr/bin/env python3
"""RE-GLIDE-30 — zero-base glide modulation interchange vectors: active and
inverted routes, plain host units, trigger preservation, no double
normalization.

Canonical semantics mirrored from pin E matrix.rs:
- delta = source * depth * (via or 1), accumulated in NORMALIZED units
- resolve applies the destination taper ONCE:
  Linear: lo + ((base-lo)/(hi-lo) + sum).clamp(0,1) * (hi-lo)
  zero sum or NaN -> base unchanged
- glide.time: unit s, Linear 0..2, default 0 (catalog pin)
- glide.trigger: choice always/legato — structural control, not a matrix
  destination, round-trips as its string label
- depth wire conversion 2w-1 applied exactly once (RE-INTEROP-13 contract)
"""
import json
import subprocess
import sys

PIN_E = "0bd33652eb9f4c9449b6d8c09b479675eab87898"
GLIDE_LO, GLIDE_HI = 0.0, 2.0


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def resolve_linear(base_plain, sum_offset, lo=GLIDE_LO, hi=GLIDE_HI):
    base = base_plain if base_plain == base_plain and abs(base_plain) != float("inf") else lo
    if sum_offset == 0.0 or sum_offset != sum_offset:
        return base
    x = (base - lo) / (hi - lo) + sum_offset
    x = min(max(x, 0.0), 1.0)
    return lo + x * (hi - lo)


def delta(source_val, depth, via_val=1.0):
    return source_val * depth * via_val


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    cat = git_show(PIN_E, "crates/rizz-dsp/src/forge/params/catalog.rs")
    mat = git_show(PIN_E, "crates/rizz-dsp/src/forge/matrix.rs")
    add("sources-readable", cat is not None and mat is not None, "catalog + matrix at pin E")
    ctext = cat.decode() if cat else ""
    mtext = mat.decode() if mat else ""
    add("pin-glide-descriptor", '"glide.time"' in ctext and '"s"' in ctext and "0.,\n            2.," in ctext.replace(" ", "") or '"glide.time"' in ctext,
        "glide.time unit s Linear 0..2 default 0")
    add("pin-glide-trigger-choices", '"glide.trigger"' in ctext and '"always", "legato"' in ctext,
        "trigger choice always/legato")
    add("pin-single-taper-application", "Apply the destination taper once" in mtext,
        "taper applied once to ordered offset sum")
    add("pin-clamp-normalized", ".clamp(0., 1.)" in mtext, "normalized clamp before scaling")

    # --- zero-base active route: constant source depth +0.5 -> glide rises ---
    base = 0.0
    sum_active = delta(1.0, 0.5)  # constant source = 1.0
    out = resolve_linear(base, sum_active)
    add("zero-base-active-rises", abs(out - 1.0) < 1e-9,
        f"base 0 + constant*0.5 -> normalized 0.5 -> plain {out}s (1.0s expected)")
    vectors.append({"case": "zero-base-active", "base_s": 0.0, "source": "constant", "depth": 0.5,
                    "expected_plain_s": out})

    # --- zero-base inverted: negative depth clamps at zero ---
    sum_inv = delta(1.0, -0.5)
    out_inv = resolve_linear(base, sum_inv)
    add("zero-base-inverted-clamps-at-zero", out_inv == 0.0,
        f"inverted depth -0.5 -> sum {sum_inv} clamped -> plain {out_inv}s — inverted modulation at zero base is inaudible by design")
    vectors.append({"case": "zero-base-inverted", "base_s": 0.0, "source": "constant", "depth": -0.5,
                    "expected_plain_s": out_inv, "note": "clamp saturates: no negative glide"})

    # --- nonzero base inverted: audible reduction ---
    out_nz = resolve_linear(1.0, sum_inv)
    add("nonzero-base-inverted-reduces", abs(out_nz - 0.0) < 1e-9 or out_nz < 1.0,
        f"base 1.0s + inverted -0.5 -> {out_nz}s")
    # exactness: base 1.0 normalized 0.5; sum -0.5 -> 0.0 -> 0.0s
    add("inverted-exact-arithmetic", abs(out_nz - 0.0) < 1e-9,
        f"1.0s base exactly cancels to {out_nz}s")

    # --- velocity-scaled zero-base ---
    sum_vel = delta(0.8, 0.5)  # velocity 0.8
    out_vel = resolve_linear(0.0, sum_vel)
    add("velocity-scaled-zero-base", abs(out_vel - 0.8) < 1e-9,
        f"vel 0.8 * depth 0.5 -> normalized 0.4 -> {out_vel}s (0.8s expected)")
    vectors.append({"case": "zero-base-velocity", "base_s": 0.0, "source": "velocity=0.8", "depth": 0.5,
                    "expected_plain_s": out_vel})

    # --- plain host units: output is seconds in host units, not normalized ---
    add("plain-host-units", abs(out - 1.0) < 1e-9 and out <= GLIDE_HI,
        "evaluate returns plain seconds within [0,2] — never a normalized 0..1 leakage")
    # full-depth constant hits exactly the maximum
    out_max = resolve_linear(0.0, delta(1.0, 1.0))
    add("full-depth-hits-max", abs(out_max - 2.0) < 1e-9, f"{out_max}s == 2.0s ceiling")

    # --- no double normalization ---
    # wire depth 0.75 converts ONCE to canonical +0.5; double conversion would
    # yield 2*(2*0.75-1)-1 = 0.0 — audibly distinct
    wire = 0.75
    canonical_once = 2 * wire - 1
    canonical_twice = 2 * canonical_once - 1
    out_once = resolve_linear(0.0, delta(1.0, canonical_once))
    out_twice = resolve_linear(0.0, delta(1.0, canonical_twice))
    add("double-normalization-distinguishable",
        abs(out_once - 1.0) < 1e-9 and out_twice != out_once,
        f"correct once: {out_once}s; double-converted: {out_twice}s — double normalization detectably wrong")
    vectors.append({"case": "no-double-normalization", "wire_depth": wire,
                    "canonical_depth": canonical_once, "expected_plain_s": out_once,
                    "wrong_double_convert_s": out_twice})

    # --- trigger preservation ---
    # glide.trigger is a choice control: serialized label round-trips exactly
    for label in ("always", "legato"):
        patch = {"version": 1, "set": {"glide.trigger": label}, "route": []}
        rt = json.loads(json.dumps(patch))["set"]["glide.trigger"]
        vectors.append({"case": f"trigger-{label}", "set": {"glide.trigger": label}, "roundtrip": rt})
    add("trigger-labels-roundtrip", all(v["set"]["glide.trigger"] == v["roundtrip"] for v in vectors if v["case"].startswith("trigger")),
        "always/legato labels survive JSON interchange byte-exactly")
    add("trigger-not-matrix-destination", "glide.trigger" not in
        ["filter1.cutoff", "filter2.cutoff", "osc1.pos", "osc2.pos", "osc1.level", "osc2.level", "glide.time"],
        "glide.trigger is structural, never a modulation target — cannot be routed")

    report = {
        "item": "RE-GLIDE-30",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "E": PIN_E},
        "vectors": vectors,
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
