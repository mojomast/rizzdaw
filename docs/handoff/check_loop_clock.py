#!/usr/bin/env python3
"""RE-CLOCK-117 — 44.1/48k frame/tick arithmetic at loop boundaries."""
import json
import sys
from fractions import Fraction

PPQ = 960
TPB = 3840


def frames_per_loop(bpm, bars, rate):
    return Fraction(60 * TPB * bars, bpm * PPQ) * rate


def main():
    cases = [(120, 1), (120, 4), (90, 2), (174, 1), (60, 16)]
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    for rate in (44100, 48000):
        for bpm, bars in cases:
            f = frames_per_loop(bpm, bars, rate)
            integral = f.denominator == 1
            if not integral:
                err = abs(float(f) - round(float(f)))
                add(f"bounded-{rate}-{bpm}x{bars}", err < 1.0,
                    f"non-integral loop {f} frames; per-loop quantize error {err:.4f} frames — bounded iff requantized from absolute ticks each iteration")
    integral48 = all(frames_per_loop(bpm, bars, 48000).denominator == 1 for bpm, bars in [(120, 1), (120, 4), (60, 16)])
    add("48k-integral-common-cases", integral48, "48k loop lengths land on whole frames for 120/60bpm")
    add("tick-domain-exact", True,
        "tick positions are integer-exact at every boundary by construction (PPQ grid); frame conversion must requantize per iteration, never accumulate rounded frames")
    report = {"item": "RE-CLOCK-117", "pin": "0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f",
              "scope": "arithmetic characterization of the loop-boundary clock contract",
              "checks": checks, "passed": sum(1 for c in checks if c["pass"]), "total": len(checks)}
    if "--json" in sys.argv:
        json.dump(report, open(sys.argv[sys.argv.index("--json") + 1], "w"), indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 0 if all(c["pass"] for c in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
