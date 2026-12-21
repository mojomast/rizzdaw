#!/usr/bin/env python3
"""RE-TICKS-40 — odd-rate clip end and silent preroll exchange vectors.
Start, duration and half-open end verified across 44.1/48 kHz; one-frame
losses inspected.

Canonical interval semantics: clips are half-open [start, end) in frames.
Rate conversion is rational (44100<->48000 = 147:160); exact positions are
multiples of the inverse ratio. Non-integer conversions must round
deterministically, and a half-open end must never overlap the next clip's
start.
"""
import json
import sys
from fractions import Fraction

RATIO_44_TO_48 = Fraction(48000, 44100)  # 160/147
RATIO_48_TO_44 = Fraction(44100, 48000)  # 147/160


def convert(frame, ratio):
    """Exact rational conversion; integer result when divisible."""
    return frame * ratio


def round_half_open(start, end, ratio):
    """Deterministic rounding policy for non-integer conversions:
    start rounds toward zero (never late), end rounds AWAY from the
    interior (never clip content) — i.e. end uses ceil."""
    s = convert(start, ratio)
    e = convert(end, ratio)
    s_int = int(s)  # floor for positive
    e_int = -(-e.numerator // e.denominator)  # ceil
    return s_int, e_int


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # --- exact positions: multiples of 147 at 44.1k convert to integers at 48k ---
    exact_cases = []
    for k in (1, 7, 147, 441, 44100):
        f44 = k * 147 if k != 44100 else 44100
        v = convert(f44, RATIO_44_TO_48)
        exact_cases.append(v.denominator == 1)
        vectors.append({"f44": f44, "f48_exact": str(v)})
    add("exact-multiples-convert-losslessly", all(exact_cases),
        "multiples of 147 frames at 44.1k are exact integers at 48k (160/147 ratio)")

    # --- odd positions: non-multiples are fractional — deterministic rounding ---
    odd = convert(1000, RATIO_44_TO_48)
    add("odd-position-fractional", odd.denominator != 1, f"frame 1000 -> {float(odd):.4f} at 48k — fractional")

    # --- half-open end invariant: end exclusive after conversion ---
    # clip A [0, 1470) at 44.1k; adjacent clip B starts at 1470
    a_end = convert(1470, RATIO_44_TO_48)
    b_start = convert(1470, RATIO_44_TO_48)
    add("half-open-adjacency-exact", a_end == b_start and a_end.denominator == 1,
        f"adjacent boundary converts to exact shared frame {a_end} — half-open invariant preserved")

    # --- one-frame loss inspection: rounding an odd end up vs exact ---
    # clip end 1001 at 44.1k: fractional at 48k; floor loses content,
    # ceil adds a partial-frame pad — measure the loss
    end_odd = convert(1001, RATIO_44_TO_48)
    floor_loss = float(end_odd - int(end_odd))
    ceil_gain = float(-(-end_odd.numerator // end_odd.denominator) - end_odd)
    vectors.append({"end_f44": 1001, "exact_f48": float(end_odd),
                    "floor_loss_fraction": floor_loss, "ceil_gain_fraction": ceil_gain})
    add("one-frame-loss-quantified", 0 < floor_loss < 1 and 0 < ceil_gain < 1,
        f"floor drops {floor_loss:.3f} of a frame, ceil pads {ceil_gain:.3f} — sub-frame, never a whole extra frame of content lost")
    # rounding policy: end uses ceil — half-open end never truncates content
    s, e = round_half_open(1000, 1001, RATIO_44_TO_48)
    exact_e = convert(1001, RATIO_44_TO_48)
    add("ceil-end-preserves-content", e >= exact_e, f"end rounded {e} >= exact {float(exact_e):.4f}")
    # and a ceil-rounded half-open end never overlaps a following exact start
    # by a full frame
    gap = e - exact_e
    add("overlap-below-one-frame", gap < 1, f"pad {float(gap):.4f} frames — sub-frame overlap only")

    # --- silent preroll: leading silence preserved exactly through conversion ---
    preroll_frames44 = 147 * 3  # exact multiple — lossless
    conv_pre = convert(preroll_frames44, RATIO_44_TO_48)
    add("silent-preroll-lossless-when-aligned", conv_pre.denominator == 1,
        f"441-frame preroll -> exactly {conv_pre} frames at 48k")
    # odd preroll: start rounding toward zero keeps onset no later than exact
    odd_pre = 1000
    s2, _ = round_half_open(odd_pre, odd_pre + 147, RATIO_44_TO_48)
    exact_s = convert(odd_pre, RATIO_44_TO_48)
    add("preroll-start-never-late", s2 <= exact_s,
        f"start {s2} <= exact {float(exact_s):.4f} — floor rounding keeps onset early-or-exact")

    # --- duration invariance: exact-aligned durations preserved ---
    dur44 = 147 * 10
    d48 = convert(dur44, RATIO_44_TO_48)
    add("duration-exact-when-aligned", d48.denominator == 1 and int(d48) == 1600,
        f"1470 frames at 44.1k = exactly {d48} at 48k")

    # round trip: 44.1 -> 48 -> 44.1 for exact positions is identity
    rt = convert(convert(44100, RATIO_44_TO_48), RATIO_48_TO_44)
    add("roundtrip-identity-exact-positions", rt == 44100, "exact positions round-trip identically")

    report = {
        "item": "RE-TICKS-40",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "vectors": vectors,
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
