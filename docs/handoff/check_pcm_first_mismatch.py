#!/usr/bin/env python3
"""RE-HISTORY-27 — compact PCM first-mismatch analyzer for paired native
traces. Detects bounded smoother versus persistent divergence, signed zeros,
channel swaps and missing first samples.

Analyzer contract (offline, synthetic validation):
Input: two PCM traces (list of frames, each frame a list of channel floats).
Output classification of the first mismatch region:
- missing-first-samples: one trace starts later — leading nonzero region in
  only one trace before alignment
- channel-swap: trace A channel order permuted relative to trace B
  (detected by cross-correlating channels at mismatch)
- signed-zero: mismatch bits are exclusively +/-0.0 sign differences
  (numerically zero, bitwise distinct) — benign but byte-visible
- bounded-smoother: divergence begins, peaks and returns to zero within a
  bounded window (typical of filter/smoother state settling), after which
  traces reconverge exactly
- persistent-divergence: mismatch does not reconverge within the trace
"""
import json
import struct
import subprocess
import sys

PIN_F = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def bits(f):
    return struct.pack("<f", f)


def frames_equal(a, b):
    return all(bits(x) == bits(y) for x, y in zip(a, b))


def first_mismatch(a, b):
    n = min(len(a), len(b))
    for i in range(n):
        if not frames_equal(a[i], b[i]):
            return i
    if len(a) != len(b):
        return n
    return None


def analyze(ref, cand):
    """Classify the divergence of cand from ref. Both are lists of frames
    (frames are lists of per-channel floats)."""
    result = {"first_mismatch_frame": None, "classes": []}
    fm = first_mismatch(ref, cand)
    result["first_mismatch_frame"] = fm
    if fm is None:
        result["classes"].append("match")
        return result

    # missing first samples: mismatch at frame 0 with one side nonzero
    # while the other is zero — or length mismatch
    if len(ref) != len(cand):
        result["classes"].append("length-mismatch")
    if fm == 0:
        nonzero_ref = any(x != 0.0 for x in ref[0])
        nonzero_cand = any(x != 0.0 for x in cand[0])
        if nonzero_ref != nonzero_cand:
            result["classes"].append("missing-first-samples")

    # signed zero: all mismatched bits are zero-sign differences
    def signed_zero_only():
        span = min(len(ref), len(cand))
        if fm >= span:
            return False  # pure length mismatch: no comparable frames
        for i in range(fm, span):
            for x, y in zip(ref[i], cand[i]):
                if bits(x) != bits(y):
                    if not (x == 0.0 and y == 0.0):
                        return False
        return True
    if signed_zero_only():
        result["classes"].append("signed-zero")
        return result

    # channel swap: at mismatch, cand channels are a permutation of ref
    if len(ref[0]) == 2 and len(cand[0]) == 2:
        # test if cand's left correlates with ref's right over a window
        win = min(256, min(len(ref), len(cand)) - fm)
        if win > 8:
            def energy(seq):
                return sum(abs(x) for x in seq)
            rl = [ref[i][0] for i in range(fm, fm + win)]
            rr = [ref[i][1] for i in range(fm, fm + win)]
            cl = [cand[i][0] for i in range(fm, fm + win)]
            cr = [cand[i][1] for i in range(fm, fm + win)]
            direct = sum(abs(x - y) for x, y in zip(rl, cl)) + sum(abs(x - y) for x, y in zip(rr, cr))
            swapped = sum(abs(x - y) for x, y in zip(rl, cr)) + sum(abs(x - y) for x, y in zip(rr, cl))
            if swapped < direct * 0.5 and energy(rl) + energy(rr) > 1e-6:
                result["classes"].append("channel-swap")
                return result

    # bounded smoother vs persistent: scan for reconvergence
    reconverge = None
    run = 0
    for i in range(fm, min(len(ref), len(cand))):
        if frames_equal(ref[i], cand[i]):
            run += 1
            if run >= 64:
                reconverge = i - 63
                break
        else:
            run = 0
    if reconverge is not None:
        result["classes"].append("bounded-smoother")
        result["reconverge_frame"] = reconverge
        result["divergence_span"] = reconverge - fm
    else:
        result["classes"].append("persistent-divergence")
    return result


def synth_trace(frames, channels=2, freq=0.01):
    import math
    return [[math.sin((i + c * 100) * freq) * 0.5 for c in range(channels)] for i in range(frames)]


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # pin read: confirm harness PCM surfaces exist at pin F
    harness = git_show(PIN_F, "crates/rizz-dsp/src/forge/harness.rs")
    add("harness-source-readable", harness is not None, "forge harness at pin F")

    base = synth_trace(1024)

    # match control
    r = analyze(base, [list(f) for f in base])
    add("control-match", r["classes"] == ["match"] and r["first_mismatch_frame"] is None,
        f"{r['classes']}")

    # missing first samples: candidate starts with zeros where ref has content
    c = [list(f) for f in base]
    for i in range(4):
        c[i] = [0.0, 0.0]
    r = analyze(base, c)
    add("missing-first-samples-detected", "missing-first-samples" in r["classes"] and r["first_mismatch_frame"] == 0,
        f"{r['classes']} at frame {r['first_mismatch_frame']}")

    # signed zero: -0.0 vs +0.0
    c = [list(f) for f in base]
    c[10] = [-0.0, 0.0]
    base_zero = [list(f) for f in base]
    base_zero[10] = [0.0, 0.0]
    r = analyze(base_zero, c)
    add("signed-zero-detected", r["classes"] == ["signed-zero"],
        f"{r['classes']} — bitwise distinct, numerically zero")

    # channel swap
    c = [[f[1], f[0]] for f in base]
    r = analyze(base, c)
    add("channel-swap-detected", "channel-swap" in r["classes"], f"{r['classes']}")

    # bounded smoother: divergence that reconverges
    c = [list(f) for f in base]
    for i in range(100, 140):
        c[i] = [x * 0.9 for x in c[i]]
    r = analyze(base, c)
    add("bounded-smoother-detected", "bounded-smoother" in r["classes"] and r.get("reconverge_frame") is not None,
        f"{r['classes']} span {r.get('divergence_span')} reconverge {r.get('reconverge_frame')}")

    # persistent divergence: permanent amplitude change
    c = [list(f) for f in base]
    for i in range(100, len(c)):
        c[i] = [x * 0.9 for x in c[i]]
    r = analyze(base, c)
    add("persistent-divergence-detected", "persistent-divergence" in r["classes"],
        f"{r['classes']}")

    # first mismatch frame accuracy
    c = [list(f) for f in base]
    c[500] = [x + 0.1 for x in c[500]]
    for i in range(501, len(c)):
        c[i] = [x + 0.1 for x in c[i]]
    r = analyze(base, c)
    add("first-mismatch-frame-exact", r["first_mismatch_frame"] == 500,
        f"frame {r['first_mismatch_frame']}")

    # length mismatch
    r = analyze(base, base[:512])
    add("length-mismatch-flagged", "length-mismatch" in r["classes"] and "persistent-divergence" in r["classes"],
        f"{r['classes']}")

    report = {
        "item": "RE-HISTORY-27",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "F": PIN_F},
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
