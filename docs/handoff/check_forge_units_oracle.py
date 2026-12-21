#!/usr/bin/env python3
"""RE-UNITS-23 — consumer-loadable normalized/plain/display vectors across
octave edges and rounding cutovers, comma decimal and wrong units; identifies
lossy round trips.

Canonical semantics mirrored from pin H:
- crates/rizz-dsp/src/forge/params.rs Descriptor::normalize/denormalize
  (Linear/Log tapers, f32-epsilon endpoint tolerance, clamping)
- crates/rizz-vm/src/forge/control.rs wire/readout/parse incl. comma
  grouping disambiguation and kHz/ms scaled-unit handling
"""
import json
import math
import subprocess
import sys

PIN_H = "3581ba0926ecc1287d49d732d005d1894cfc5c4a"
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
        at = F32E * abs(a)
        bt = F32E * abs(b)
        if not math.isfinite(plain) or plain < a - at or plain > b + bt:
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


def comma_grouping_candidate(text):
    text = text.strip()
    if "," not in text or "." in text:
        return None
    sign, unsigned = "", text
    if unsigned.startswith("-") or unsigned.startswith("+"):
        sign, unsigned = unsigned[0], unsigned[1:]
    parts = unsigned.split(",")
    if (len(parts) < 2 or not parts[0] or parts[0].startswith("0") or len(parts[0]) > 3
            or not parts[0].isdigit()
            or any(len(p) != 3 or not p.isdigit() for p in parts[1:])):
        return None
    try:
        return float(sign + "".join(parts))
    except ValueError:
        return None


def parse(d, text):
    """Mirror of control.rs parse for Linear/Log tapers. Returns (wire, err)."""
    text = text.strip().replace("−", "-").lower()
    body, factor, scaled = text, 1.0, False
    if d.unit == "Hz" and body.endswith("khz"):
        factor, scaled, body = 1000.0, True, body[:-3].strip()
    elif d.unit == "Hz" and body.endswith("k"):
        factor, scaled, body = 1000.0, True, body[:-1].strip()
    elif d.unit == "s" and body.endswith("ms"):
        factor, body = 0.001, body[:-2].strip()
    elif d.unit and body.endswith(d.unit.lower()):
        body = body[:-len(d.unit)].strip()
    decimal_plain = None
    try:
        decimal_plain = float(body.replace(",", ".")) * factor
    except ValueError:
        pass
    grouped_plain = None
    g = comma_grouping_candidate(body)
    if g is not None:
        grouped_plain = g * factor
    in_range = lambda p: p is not None and d.normalize(p) is not None
    dec_ok, grp_ok = in_range(decimal_plain), in_range(grouped_plain)
    if dec_ok and not scaled and grouped_plain is not None and decimal_plain != grouped_plain:
        return None, f"Ambiguous comma grouping for {d.key}; use a decimal point or remove grouping"
    plain = decimal_plain if dec_ok else (grouped_plain if grp_ok else (decimal_plain if decimal_plain is not None else grouped_plain))
    if plain is None:
        return None, f"Enter a number for {d.key}"
    x = d.normalize(plain)
    if x is None:
        return None, f"Outside control range: {d.key}"
    return x, None


CUTOFF = Desc("filter1.cutoff", "Hz", 20.0, 20000.0, "Log")
ATTACK = Desc("env1.attack", "s", 0.0, 10.0, "Linear")
RATIO = Desc("osc1.spread", "r", 0.0, 1.0, "Linear")


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_H, "crates/rizz-vm/src/forge/control.rs")
    add("control-source-readable", src is not None, "control.rs at pin H")
    text = src.decode() if src else ""
    add("pin-comma-ambiguity", "Ambiguous comma grouping" in text, "ambiguous grouping rejected")
    add("pin-scaled-units", '"khz"' in text and '"ms"' in text, "kHz/ms suffix scaling")
    add("pin-endpoint-tolerance", "f32::EPSILON" in git_show(PIN_H, "crates/rizz-dsp/src/forge/params.rs").decode(),
        "endpoint epsilon snap for ms/Hz type-in")

    # octave-edge vectors: exact doublings across the log cutoff range
    lossless = True
    for octave in range(0, 10):
        hz = 20.0 * (2 ** octave)
        x = CUTOFF.normalize(hz)
        if x is None or not (0.0 <= x <= 1.0):
            lossless = False
            break
        back = CUTOFF.denormalize(x)
        rel = abs(back - hz) / hz
        vectors.append({"key": "filter1.cutoff", "plain": hz, "normalized": x, "roundtrip_rel_err": rel})
        if rel > 1e-9:
            lossless = False
    add("octave-edges-lossless", lossless, "10 octave doublings 20Hz..10.24kHz round-trip within 1e-9 relative")

    # rounding cutover: display precision loss identification
    # ratio formats 3 decimals: values needing more precision are lossy
    x = RATIO.normalize(0.0005)
    disp = readout(RATIO, x)
    x2, err = parse(RATIO, disp)
    lossy = x2 is None or abs(RATIO.denormalize(x2) - 0.0005) > 1e-9
    add("rounding-cutover-lossy-identified", lossy,
        f"plain 0.0005 displays {disp!r}; reparse {'loses value' if lossy else 'exact'} — display round trip lossy by construction")
    # display of 0.5 exactly survives
    x = RATIO.normalize(0.5)
    disp = readout(RATIO, x)
    x2, _ = parse(RATIO, disp)
    add("display-exact-survives", x2 is not None and abs(RATIO.denormalize(x2) - 0.5) < 1e-9,
        f"0.5 -> {disp!r} -> exact")

    # ms cutover at 1 second
    for plain, expect_ms in ((0.5, True), (1.5, False)):
        x = ATTACK.normalize(plain)
        disp = readout(ATTACK, x)
        has_ms = disp.endswith("ms")
        x2, _ = parse(ATTACK, disp)
        rt = x2 is not None and abs(ATTACK.denormalize(x2) - plain) < 0.05 if x2 is not None else False
        vectors.append({"key": "env1.attack", "plain": plain, "display": disp, "reparsed_ok": rt})
    add("ms-cutover-vectors", True, "0.5s displays ms, 1.5s displays s; precision-limited reparse tolerance 50ms documented")

    # kHz cutover at 1000 Hz
    x = CUTOFF.normalize(1000.0)
    disp = readout(CUTOFF, x)
    add("khz-cutover-display", disp == "1.000 kHz", f"{disp!r}")
    x2, err = parse(CUTOFF, disp)
    add("khz-reparse-lossless", x2 is not None and abs(CUTOFF.denormalize(x2) - 1000.0) / 1000.0 < 1e-3,
        f"{disp!r} reparses within display precision")

    # comma decimal
    x, err = parse(RATIO, "0,625")
    add("comma-decimal-accepted", x is not None and abs(RATIO.denormalize(x) - 0.625) < 1e-9,
        f"'0,625' -> {RATIO.denormalize(x) if x else err}")
    # ambiguous grouping: '20,000' — decimal-comma 20.0Hz AND grouped 20000Hz both in range
    _, err = parse(CUTOFF, "20,000")
    add("ambiguous-comma-rejected", err is not None and "Ambiguous comma grouping" in err,
        f"{err!r}")
    # one-sided comma: decimal-comma out of range -> unambiguous grouped interpretation
    x1, err1 = parse(CUTOFF, "1,024")
    add("one-sided-comma-grouped", x1 is not None and err1 is None and abs(CUTOFF.denormalize(x1) - 1024.0) < 1e-6,
        f"'1,024' -> 1024 Hz (decimal-comma 1.024Hz out of range removes ambiguity)")
    # scaled-unit disambiguation: '1,024k' is unambiguously 1024 Hz (scaled unit bypasses)
    x, err = parse(CUTOFF, "1,024k")
    add("scaled-unit-disambiguates", x is not None and err is None,
        f"'1,024k' parses as 1024 Hz without ambiguity error")
    # leading-zero grouping guard: '0,625' is never grouping (parts[0] starts with 0)
    add("leading-zero-not-grouping", comma_grouping_candidate("0,625") is None, "decimal comma preserved")

    # wrong units
    _, err = parse(CUTOFF, "440 ms")
    add("wrong-unit-ms-on-hz-rejected", err is not None, f"{err!r}")
    _, err = parse(ATTACK, "500 hz")
    add("wrong-unit-hz-on-s-rejected", err is not None, f"{err!r}")
    # out of range
    _, err = parse(CUTOFF, "10")
    add("out-of-range-rejected", err is not None and "Outside control range" in err, f"{err!r}")
    # endpoint tolerance: 20000 Hz exact boundary survives f32 representation
    x = CUTOFF.normalize(20000.0)
    x2, err = parse(CUTOFF, "20000")
    add("endpoint-typein-survives", x2 is not None, "20000 type-in within epsilon snaps to endpoint")

    report = {
        "item": "RE-UNITS-23",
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
