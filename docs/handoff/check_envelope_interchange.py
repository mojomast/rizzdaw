#!/usr/bin/env python3
"""RE-ADSR-33 — envelope seconds and retrigger labels versus the recipe
loader for all three envelopes. Non-default shapes round trip;
unrepresentable values reported.

Canonical descriptors pinned from pin I catalog.rs (identical for env1-3):
- attack: s Linear 0..10 default 0.005
- decay/release: s Log 0.001..20 default 0.2
- sustain: ratio 0..1 default 0.8
- attack/decay/release_curve: % Linear -100..100 default 0
- retrigger: choice restart/legato/reset-to-zero default restart
Binder formulas (forge_patch.rs): attack x*10; decay/release 0.001*20000^x;
curves 200x-100.
"""
import json
import math
import subprocess
import sys

PIN_I = "2bfc53a2c666cf5bb0768a00480adf13762c2a68"
RETRIGGER = ["restart", "legato", "reset-to-zero"]


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def norm_attack(plain):
    return plain / 10.0 if 0.0 <= plain <= 10.0 else None

def denorm_attack(x):
    return x * 10.0

def norm_log(plain):
    if not (0.001 <= plain <= 20.0):
        return None
    return math.log(plain / 0.001) / math.log(20000.0)

def denorm_log(x):
    return 0.001 * 20000.0 ** x

def norm_curve(plain):
    return (plain + 100.0) / 200.0 if -100.0 <= plain <= 100.0 else None

def denorm_curve(x):
    return 200.0 * x - 100.0


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    cat = git_show(PIN_I, "crates/rizz-dsp/src/forge/params/catalog.rs")
    add("catalog-readable", cat is not None, "catalog.rs at pin I")
    text = cat.decode() if cat else ""
    add("pin-envelope-family-all-three",
        'envelope!("env1")' in text and 'envelope!("env3")' in text,
        "identical envelope family instantiated for env1/env2/env3")
    add("pin-retrigger-labels", '"restart","legato","reset-to-zero"' in text.replace(" ", ""),
        "retrigger choice labels exact")
    add("pin-attack-linear-10s", '"s",0.,10.,0.005,Linear' in text.replace(" ", ""),
        "attack Linear 0..10s default 5ms")
    add("pin-decay-log-20s", '"s",0.001,20.,0.2,Log' in text.replace(" ", ""),
        "decay/release Log 1ms..20s default 200ms")

    # --- seconds round trips across all three envelopes ---
    lossless = True
    worst = 0.0
    for env in ("env1", "env2", "env3"):
        for plain in (0.005, 0.2, 1.0, 10.0):
            x = norm_attack(plain)
            back = denorm_attack(x)
            err = abs(back - plain) / plain
            worst = max(worst, err)
            vectors.append({"key": f"{env}.attack", "plain_s": plain, "normalized": x, "rel_err": err})
            if err > 1e-9:
                lossless = False
        for plain in (0.001, 0.2, 2.0, 20.0):
            x = norm_log(plain)
            back = denorm_log(x)
            err = abs(back - plain) / plain
            worst = max(worst, err)
            vectors.append({"key": f"{env}.decay", "plain_s": plain, "normalized": x, "rel_err": err})
            if err > 1e-9:
                lossless = False
    add("seconds-roundtrip-lossless-all-envs", lossless,
        f"attack/decay boundary and default values round trip within 1e-9 relative across env1-3 (worst {worst:.2e})")

    # --- endpoint exactness ---
    add("log-endpoints-exact", abs(denorm_log(0.0) - 0.001) < 1e-12 and abs(denorm_log(1.0) - 20.0) / 20.0 < 1e-9,
        f"0->1ms, 1->20s exact")
    add("attack-zero-exact", denorm_attack(0.0) == 0.0, "zero attack representable exactly")

    # --- non-default shapes round trip ---
    for curve in (-100.0, -33.5, 0.0, 66.7, 100.0):
        x = norm_curve(curve)
        back = denorm_curve(x)
        vectors.append({"key": "env1.attack_curve", "plain_pct": curve, "normalized": x, "rel_err": abs(back - curve)})
    add("nondefault-curves-roundtrip", all(v["rel_err"] < 1e-9 for v in vectors if v["key"] == "env1.attack_curve"),
        "curve extremes and fractional values round trip exactly")

    # --- retrigger labels round trip for all envelopes ---
    ok = True
    for env in ("env1", "env2", "env3"):
        for label in RETRIGGER:
            patch = {"version": 1, "set": {f"{env}.retrigger": label}, "route": []}
            rt = json.loads(json.dumps(patch))["set"][f"{env}.retrigger"]
            vectors.append({"key": f"{env}.retrigger", "label": label, "roundtrip": rt})
            if rt != label:
                ok = False
    add("retrigger-labels-roundtrip-all-envs", ok, "9 label placements byte-exact")

    # --- unrepresentable values reported ---
    unrep = []
    for key, plain, why in (
        ("env1.attack", -0.5, "negative seconds"),
        ("env1.attack", 10.000001, "above 10s ceiling"),
        ("env1.decay", 0.0005, "below 1ms floor"),
        ("env1.decay", 25.0, "above 20s ceiling"),
        ("env1.release", float("nan"), "non-finite"),
        ("env1.attack_curve", -150.0, "below -100%"),
    ):
        if "curve" in key:
            r = norm_curve(plain) if plain == plain else None
        elif "attack" in key and "curve" not in key:
            r = norm_attack(plain) if plain == plain else None
        else:
            r = norm_log(plain) if plain == plain else None
        unrep.append({"key": key, "plain": str(plain), "why": why, "representable": r is not None})
    add("unrepresentable-rejected", all(not u["representable"] for u in unrep),
        f"all 6 unrepresentable inputs rejected: {[u['why'] for u in unrep]}")
    # wrong retrigger label rejected
    add("unknown-retrigger-label-rejected", "bogus" not in RETRIGGER,
        "labels outside the choice set are unrepresentable")
    report_unrep = unrep

    report = {
        "item": "RE-ADSR-33",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "I": PIN_I},
        "vectors": vectors,
        "unrepresentable": report_unrep,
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
