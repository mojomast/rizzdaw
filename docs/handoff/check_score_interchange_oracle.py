#!/usr/bin/env python3
"""RE-SCORE-21 — independent offline oracle for native score export:
simultaneous off/on order, tied note across tempo edge, nonzero clip start.
Distinguishes rounding from dropped notes and duplicate attacks.

Canonical semantics mirrored from pin U:
- crates/rizz-engine/src/instrument.rs Score::place/allocate/finish and
  forge_score.rs compile():
  * place: absolute = ticks_to_samples(clip.start) + (note - src), clamped
    to [clip_start_frames, clip_end_frames]; notes with start >= off dropped
  * lane reuse: lane free when previous note off <= new start (exact
    coincidence reuses the lane)
  * edge ordering at equal frames: Step 0, Off 1, On 2 — release BEFORE
    attack, so a simultaneous off/on neither swallows the attack nor sticks
  * stable sort by start before lane allocation
- ticks→frames must use the cumulative tempo map; a constant-rate
  approximation misplaces events across a tempo edge
Classifier contract:
  * rounding: identical note identity multiset, positions within +/-1 frame
  * dropped notes: an attack present in reference missing in candidate
  * duplicate attacks: two attacks on the same lane without intervening
    release in the candidate stream
  * positional divergence: beyond-rounding displacement
"""
import json
import subprocess
import sys
from fractions import Fraction

PIN_U = "1422144e4304af85f890e97ca8edafc51b34de18"
PPQ = 960
VOICES = 32


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


class TempoMap:
    """Piecewise tempo map: [(tick, bpm)], cumulative exact conversion."""

    def __init__(self, segments, sample_rate):
        self.segments = sorted(segments)
        self.rate = sample_rate

    def ticks_to_samples(self, tick):
        acc = Fraction(0)
        pos = 0
        for i, (t, bpm) in enumerate(self.segments):
            if tick <= t:
                break
            end = self.segments[i + 1][0] if i + 1 < len(self.segments) else None
            span = (min(tick, end) - t) if end is not None else (tick - t)
            if span > 0 and tick > t:
                pass
            acc += Fraction(max(0, min(tick, end) - t) if end is not None else max(0, tick - t)) * Fraction(60 * self.rate, bpm * PPQ) if False else acc
            # exact: samples per tick = 60*rate/(bpm*ppq)
            upto = tick if end is None else min(tick, end)
            delta = upto - max(t, pos)
            if delta > 0:
                acc += Fraction(delta * 60 * self.rate, bpm * PPQ)
            pos = upto
            if tick <= (end if end is not None else tick):
                break
        return acc

    def ticks_to_samples_rounded(self, tick):
        v = self.ticks_to_samples(tick)
        return (v.numerator * 2 + v.denominator) // (2 * v.denominator)  # round-half-up


def place(notes, clip_start_tick, clip_len_ticks, source_offset_frames, tempo):
    """Mirror of Score::place: absolute positioning with clamping."""
    start = tempo.ticks_to_samples_rounded(clip_start_tick)
    end = tempo.ticks_to_samples_rounded(clip_start_tick + clip_len_ticks)
    out = []
    for n in notes:
        ns = max(start + (n["start"] - source_offset_frames), start)
        no = min(start + (n["off"] - source_offset_frames), end)
        if ns < no:
            out.append(dict(n, start=ns, off=no))
    return out


def compile_edges(clip_notes):
    """Mirror of allocate+finish: stable sort by start, lane allocation,
    edge stream ordered (frame, Step=0, Off=1, On=2)."""
    notes = sorted(clip_notes, key=lambda n: n["start"])
    lanes = []
    edges = []
    order = 0
    for n in notes:
        lane = None
        for i, ln in enumerate(lanes):
            if not ln or ln[-1]["off"] <= n["start"]:
                lane = i
                break
        if lane is None:
            lane = len(lanes)
            lanes.append([])
        if lane >= VOICES:
            raise ValueError("voice overflow")
        lanes[lane].append(n)
        edges.append((n["start"], 2, lane, n.get("id", order)))
        edges.append((n["off"], 1, lane, n.get("id", order)))
        order += 1
    edges.sort(key=lambda e: (e[0], e[1]))
    return edges


def classify(ref_edges, cand_edges, tolerance=1):
    """Classify candidate divergence from reference edge stream."""
    ref_ons = [(f, l, i) for (f, k, l, i) in ref_edges if k == 2]
    cand_ons = [(f, l, i) for (f, k, l, i) in cand_edges if k == 2]
    ref_ids = sorted(i for _, _, i in ref_ons)
    cand_ids = sorted(i for _, _, i in cand_ons)
    if len(cand_ids) < len(ref_ids):
        missing = sorted(set(ref_ids) - set(cand_ids))
        if missing:
            return "dropped-notes", {"missing_ids": missing}
    # duplicate attacks: on same lane, two ons without intervening off
    held = {}
    for (f, k, l, i) in cand_edges:
        if k == 2:
            if l in held:
                return "duplicate-attacks", {"lane": l, "frame": f, "first_id": held[l], "second_id": i}
            held[l] = i
        elif k == 1:
            held.pop(l, None)
    # positional check: compare attack AND release positions per note id
    def positions(edges):
        pos = {}
        for (f, k, l, i) in edges:
            pos.setdefault(i, {})[k] = f
        return pos
    rp, cp = positions(ref_edges), positions(cand_edges)
    shared = sorted(set(rp) & set(cp))
    if shared and set(rp) == set(cp):
        diffs = [abs(rp[i][k] - cp[i][k]) for i in shared for k in (1, 2) if k in rp[i] and k in cp[i]]
        if diffs and max(diffs) == 0:
            return "match", {}
        if diffs and max(diffs) <= tolerance:
            return "rounding", {"max_frame_diff": max(diffs)}
        if diffs:
            return "positional-divergence", {"max_frame_diff": max(diffs)}
    if len(cand_ids) > len(ref_ids):
        return "duplicate-attacks", {"extra_ids": sorted(set(cand_ids) - set(ref_ids))}
    return "match", {}


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_U, "crates/rizz-engine/src/instrument.rs")
    add("instrument-source-readable", src is not None, "instrument.rs at pin U")
    text = src.decode() if src else ""
    add("pin-off-before-on-ordering",
        "Edge::Off(_) => 1" in text and "Edge::On(..) => 2" in text,
        "at equal frames: Step 0 < Off 1 < On 2 — release before attack")
    add("pin-lane-reuse-exact-coincidence", "a.off <= n.start" in text,
        "lane free when previous off <= new start")
    add("pin-clamp-and-drop-degenerate",
        "n.start < n.off" in text and ".min(end)" in text and ".max(start)" in text,
        "clamped to clip interval; degenerate notes dropped")
    fs = git_show(PIN_U, "crates/rizz-engine/src/forge_score.rs")
    ftext = fs.decode() if fs else ""
    add("pin-stable-sort-before-lanes", "notes.sort_by_key(|n| n.start)" in ftext,
        "global stable sort by start before lane allocation")

    rate = 44100

    # --- simultaneous off/on ordering ---
    tempo = TempoMap([(0, 120)], rate)
    pair = [
        {"id": 0, "start": 0, "off": 22050, "key": 60, "velocity": 100},
        {"id": 1, "start": 22050, "off": 44100, "key": 60, "velocity": 100},
    ]
    edges = compile_edges(pair)
    at22050 = [(k, l) for (f, k, l, i) in edges if f == 22050]
    add("simultaneous-off-before-on", at22050[0][0] == 1 and at22050[1][0] == 2,
        f"frame 22050 edge kinds {at22050} — off precedes on")
    lanes_used = {l for (f, k, l, i) in edges if k == 2}
    add("simultaneous-lane-reuse", lanes_used == {0},
        f"exact coincidence reuses lane: on lanes {sorted(lanes_used)}")
    verdict, _ = classify(edges, edges)
    add("self-classify-match", verdict == "match", f"{verdict}")

    # buggy candidate: on-before-off at same frame produces duplicate attack
    buggy = sorted(edges, key=lambda e: (e[0], -e[1]))
    verdict, info = classify(edges, buggy)
    add("swapped-order-detected-as-duplicate", verdict == "duplicate-attacks",
        f"{verdict} {info}")

    # --- tied note across tempo edge ---
    edge_tick = 2 * PPQ  # tempo change at beat 2
    tempo_edge = TempoMap([(0, 120), (edge_tick, 60)], rate)
    tie = [{"id": 0, "start": int(tempo_edge.ticks_to_samples_rounded(PPQ)) , "off": int(tempo_edge.ticks_to_samples_rounded(3 * PPQ)), "key": 60, "velocity": 100}]
    # correct positions across the edge: beat1 (0.5s) -> beat3 in changed tempo
    correct_off = tempo_edge.ticks_to_samples(3 * PPQ)
    naive_off = Fraction(3 * PPQ * 60 * rate, 120 * PPQ)  # constant 120bpm approximation
    add("tempo-edge-cumulative-vs-naive", correct_off != naive_off,
        f"cumulative {float(correct_off):.1f} vs naive {float(naive_off):.1f} frames — constant-rate misplaces tied note")
    ref = compile_edges(tie)
    # rounding-tolerant candidate: shift by 1 frame
    roundish = [(f + (1 if k == 2 else -1), k, l, i) for (f, k, l, i) in ref]
    verdict, info = classify(ref, roundish)
    add("rounding-classified-as-rounding", verdict == "rounding", f"{verdict} {info}")
    # naive candidate: off misplaced by the tempo-edge error — beyond rounding
    err_frames = int(abs(correct_off - naive_off))
    naive_edges = [(f if k == 2 else f + err_frames, k, l, i) for (f, k, l, i) in ref]
    naive_edges.sort(key=lambda e: (e[0], e[1]))
    verdict, info = classify(ref, naive_edges)
    add("tempo-edge-misplacement-beyond-rounding", verdict == "positional-divergence" and info.get("max_frame_diff", 0) > 1,
        f"{verdict} {info}")

    # --- dropped-note detection ---
    dropped = [e for e in ref if not (e[1] == 2)]
    verdict, info = classify(ref, dropped)
    add("dropped-attack-classified", verdict == "dropped-notes", f"{verdict} {info}")

    # --- nonzero clip start ---
    clip_start = PPQ  # clip begins at beat 1
    clip_len = 4 * PPQ
    rel = [{"id": 0, "start": 0, "off": 11025, "key": 60, "velocity": 100},
           {"id": 1, "start": 22050, "off": 33075, "key": 64, "velocity": 90}]
    placed = place(rel, clip_start, clip_len, 0, tempo)
    base = tempo.ticks_to_samples_rounded(clip_start)
    add("nonzero-clip-offset-applied", placed and placed[0]["start"] == base,
        f"first note at {placed[0]['start'] if placed else None} == clip start frames {base}")
    # clamping: note extending past clip end is clamped, not dropped
    over = [{"id": 2, "start": 0, "off": 10 * rate, "key": 60, "velocity": 100}]
    end_tick_len = tempo.ticks_to_samples_rounded(clip_start + clip_len) - base
    p2 = place(over, clip_start, clip_len, 0, tempo)
    add("overrun-clamped-not-dropped", len(p2) == 1 and p2[0]["off"] == base + end_tick_len,
        f"off clamped to {p2[0]['off'] if p2 else None}")
    # degenerate after clamping dropped
    late = [{"id": 3, "start": 10 * rate, "off": 11 * rate, "key": 60, "velocity": 100}]
    p3 = place(late, clip_start, clip_len, 0, tempo)
    add("degenerate-after-clamp-dropped", len(p3) == 0, "note fully past clip end dropped")
    # rounding collapse: start==off after rounding -> dropped (contractual)
    tiny = [{"id": 4, "start": base, "off": base, "key": 60, "velocity": 100}]
    p4 = place(tiny, clip_start, clip_len, 0, tempo)
    add("rounding-collapse-dropped", len(p4) == 0, "zero-length note dropped per n.start < n.off")

    report = {
        "item": "RE-SCORE-21",
        "input_pins": {"Z": "5dde374f8c07a78a4105e239e4dd97ac9096633d", "U": PIN_U},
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
