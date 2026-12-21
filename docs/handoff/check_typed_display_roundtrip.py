#!/usr/bin/env python3
"""RE-KEYS-35 — typed display round-trips on unit conversion boundaries and
half steps. Normalized precision compared separately from display string
stability.

Canonical semantics mirrored from pin H control.rs:
- readout: r->3 decimals; s<1 -> '{:.1} ms'; Hz>=1000 -> '{:.3} kHz';
  else '{:.2} unit'
- parse: kHz/ms scaled suffixes, comma disambiguation, endpoint epsilon snap
- step: coarse = 1% of normalized span; fine modifier x0.1 (continuous)
- detune: cents Linear 0..100 default 10 — 100 cents is one half step
"""
import json
import math
import subprocess
import sys

PIN_H = "21e6bbcc2468f09e5c55914d6c53e2a0c56e676f"
F32E = 1.1920928955078125e-07


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


class Desc:
    def __init__(self, key, unit, a, b, taper):
        self.key, self.unit, self.min, self.max, self.taper = key, unit, a, b, taper

    def denormalize(self, x):
        if not (0.0 <= x <= 1.0):
            return None
        a, b = float(self.min), float(self.max)
        if self.taper == "Linear":
            return a + (b - a) * x
        if self.taper == "Log":
            return min(max(a * (b / a) ** x, a), b)
        return None

    def normalize(self, plain):
        a, b = float(self.min), float(self.max)
        if not math.isfinite(plain) or plain < a - F32E * abs(a) or plain > b + F32E * abs(b):
            return None
        plain = min(max(plain, a), b)
        if self.taper == "Linear":
            return (plain - a) / (b - a)
        if self.taper == "Log":
            return math.log(plain / a) / math.log(b / a)
        return None


def readout(d, x):
    plain = d.denormalize(x)
    if plain is None:
        return None
    if d.unit == "r":
        return f"{plain:.3f}"
    if d.unit == "s" and plain < 1.0:
        return f"{plain * 1000.:.1f} ms"
    if d.unit == "Hz" and plain >= 1000.0 * (1.0 - 1e-12):
        return f"{plain / 1000.:.3f} kHz"
    if d.unit == "":
        return f"{plain:.2f}"
    return f"{plain:.2f} {d.unit}"


def parse_simple(d, text):
    """Simplified parse mirror for numeric cases (no grouping ambiguity here)."""
    body = text.strip().lower()
    factor = 1.0
    if d.unit == "Hz" and body.endswith("khz"):
        factor, body = 1000.0, body[:-3].strip()
    elif d.unit == "s" and body.endswith("ms"):
        factor, body = 0.001, body[:-2].strip()
    elif d.unit and body.endswith(d.unit.lower()):
        body = body[:-len(d.unit)].strip()
    try:
        plain = float(body.replace(",", ".")) * factor
    except ValueError:
        return None
    return d.normalize(plain)


CUTOFF = Desc("filter1.cutoff", "Hz", 20.0, 20000.0, "Log")
ATTACK = Desc("env1.attack", "s", 0.0, 10.0, "Linear")
DETUNE = Desc("osc1.detune", "cents", 0.0, 100.0, "Linear")


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_H, "crates/rizz-vm/src/forge/control.rs")
    add("control-readable", src is not None, "control.rs at pin H (accepted unit matrix pin)")
    text = src.decode() if src else ""
    add("pin-step-percent-span", "one\r\npercent" in text or "percent of the normalized span" in text,
        "coarse step = 1% normalized span")
    add("pin-fine-ratio", "FINE_STEP_RATIO: f64 = 0.1" in text, "fine modifier x0.1")
    cat = git_show(PIN_H, "crates/rizz-dsp/src/forge/params/catalog.rs")
    cattext = cat.decode() if cat else ""
    add("pin-detune-cents", ".detune" in cattext and "cents" in cattext, "detune cents Linear 0..100 (catalog pin)")

    # --- unit conversion boundary: Hz/kHz cutover at 1000 ---
    # just below: displays in Hz; at/above: kHz — boundary display stability
    for hz in (999.9, 1000.0, 1000.1):
        x = CUTOFF.normalize(hz)
        disp = readout(CUTOFF, x)
        vectors.append({"key": "cutoff", "plain": hz, "display": disp})
    add("hz-khz-boundary-display-split",
        vectors[0]["display"].endswith("Hz") and vectors[1]["display"] == "1.000 kHz" and vectors[2]["display"].endswith("kHz"),
        f"999.9 -> {vectors[0]['display']!r}; 1000 -> {vectors[1]['display']!r}; 1000.1 -> {vectors[2]['display']!r}")

    # display-string stability: same normalized value always yields same string
    x = CUTOFF.normalize(1000.0)
    add("display-string-deterministic", readout(CUTOFF, x) == readout(CUTOFF, x) == "1.000 kHz",
        "display is a pure function of the normalized position")

    # normalized precision vs display precision SEPARATED:
    # typed '1.0004 kHz' retains full normalized precision even though the
    # display rounds back to '1.000 kHz' — the two precision domains differ
    x_typed = parse_simple(CUTOFF, "1.0004khz")
    plain_typed = CUTOFF.denormalize(x_typed)
    disp_back = readout(CUTOFF, x_typed)
    add("normalized-precision-exceeds-display",
        abs(plain_typed - 1000.4) < 0.05 and disp_back == "1.000 kHz",
        f"typed 1000.4Hz holds plain {plain_typed:.2f} but displays {disp_back!r} — wire precision survives display rounding")
    vectors.append({"key": "cutoff", "typed": "1.0004khz", "plain": plain_typed, "redisplay": disp_back,
                    "precision_note": "normalized wire exact; display lossy"})

    # --- ms/s cutover at 1 second ---
    for sec in (0.9999, 1.0, 1.0001):
        x = ATTACK.normalize(sec)
        disp = readout(ATTACK, x)
        vectors.append({"key": "attack", "plain": sec, "display": disp})
    add("ms-s-boundary-display-split",
        vectors[-3]["display"].endswith("ms") and not vectors[-2]["display"].endswith("ms"),
        f"0.9999s -> {vectors[-3]['display']!r}; 1.0s -> {vectors[-2]['display']!r}")
    # typed ms across the boundary: '1000 ms' is exactly 1s — unit conversion
    # boundary crossing through type-in
    x_ms = parse_simple(ATTACK, "1000 ms")
    x_s = parse_simple(ATTACK, "1 s")
    add("typed-boundary-crossing-exact",
        x_ms is not None and x_s is not None and abs(x_ms - x_s) < 1e-9,
        f"'1000 ms' and '1 s' normalize identically ({x_ms} vs {x_s}) — boundary is unit-cosmetic only")

    # --- half steps: detune cents ---
    # one half step = exactly 100 cents = the range ceiling
    x_full = DETUNE.normalize(100.0)
    add("halfstep-ceiling-exact", x_full == 1.0, "100 cents (one half step) is normalized 1.0 exactly")
    # quarter/half cent precision through type-in
    x_half_cent = parse_simple(DETUNE, "50.5")
    plain = DETUNE.denormalize(x_half_cent)
    add("half-cent-typed-precision", abs(plain - 50.5) < 1e-9,
        f"typed 50.5 cents exact (display '{readout(DETUNE, x_half_cent)}' shows 2 decimals — stable here)")
    # stepping: coarse step on detune = 1% of normalized span = 1 cent
    step_normalized = 0.01
    cents_per_coarse = DETUNE.denormalize(0.0 + step_normalized) - DETUNE.denormalize(0.0)
    add("coarse-step-one-cent", abs(cents_per_coarse - 1.0) < 1e-9,
        f"one coarse step = {cents_per_coarse:.3f} cents; one half step = 100 coarse steps")
    fine_cents = cents_per_coarse * 0.1
    add("fine-step-tenth-cent", abs(fine_cents - 0.1) < 1e-9,
        f"fine step = {fine_cents:.2f} cents")

    # display stability under stepping: 1-cent steps produce stable distinct
    # displays (2-decimal readout has 100x margin)
    x0 = DETUNE.normalize(10.0)
    x1 = DETUNE.normalize(11.0)
    add("stepped-displays-distinct", readout(DETUNE, x0) != readout(DETUNE, x1),
        f"{readout(DETUNE, x0)!r} vs {readout(DETUNE, x1)!r} — display tracks coarse steps exactly")

    report = {
        "item": "RE-KEYS-35",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "H": PIN_H},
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
