"""Q2 serial/resident matrix. Run with python3 benches/perf/matrix.py -h."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import platform
import re
import statistics
import struct
import subprocess
import sys


CASES = ("sparse", "dense", "near-dense", "nested", "wide1", "wide8",
         "wide32", "wide64", "deep", "routing", "edits", "retire-full", "offsets")
BLOCK, RATE, WARMUP, CALLS = 256, 48000, 32, 1024
MIN_PAIRS = 6
FULL_ORACLES = {"sparse", "nested", "dense", "near-dense", "offsets"}
FRAMES = BLOCK * CALLS
SETTINGS = dict(seed=188, rate=RATE, block=BLOCK, channels=2, warmup=WARMUP, workers=0)
DEFAULT_REGRESSION_BOUNDS = dict(p50=-5.0, p95=-5.0, p99=-5.0, max=None, rss=-5.0)
ORDERING_BIAS_LIMITATION = (
    "Baseline and candidate archives were collected in separate non-interleaved runs; "
    "thermal drift, frequency scaling, or background load shifts between runs can "
    "confound timing deltas. Use interleaved live collection "
    "(--baseline-probe / --candidate-probe) to control ordering bias."
)
PROVENANCE_SPECS = (
    ("baseline_revision", "[a-f0-9]{40}", "40-hex lowercase SHA"),
    ("candidate_revision", "[a-f0-9]{40}", "40-hex lowercase SHA"),
    ("baseline_probe", "[0-9a-f]{64}", "64-hex lowercase SHA-256"),
    ("candidate_probe", "[0-9a-f]{64}", "64-hex lowercase SHA-256"),
)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def check_fault(case, plan, starved, late):
    # None = absent capability. Fault-only vectors do not qualify normal runs.
    require(case in CASES or case in ("slow-reader", "late-worker"), "unknown fault")
    expected = {"retire-full": (1, None, None), "slow-reader": (0, BLOCK, None),
                "late-worker": (0, None, 1)}.get(case, (0, None, None))
    actual = (plan, starved, late)
    require(all(x is None or type(x) is int for x in actual) and actual == expected,
            f"{case}: expected fault counters {expected}, got {actual}")


def check_delayed_completion(case, counters, live, offline_error, offline_frames):
    """Three mono blocks, one missing contribution in block 2, recovery in 3.

    This contract vector is separate from actual serial measurements. Future
    adapters must inject a terminal offline failure, not just a short delay.
    """
    require(case in ("slow-reader", "late-worker"), "expected a delayed completion")
    check_fault(case, *counters)
    # Independent 1/8 bed. Target contributes 1/8, 2/8, 3/8. Do not fill
    # block 2 from old audio or accept the late block 2 as block 3.
    expected = [0.25]*BLOCK + [0.125]*BLOCK + [0.5]*BLOCK
    require(list(live) == expected, "stale, missing or double-processed contribution")
    require(offline_error is True and offline_frames == 0, "published incomplete export")


def check_audio(case, pcm):
    """Independent sample-domain oracle for schedules without nonlinear DSP."""
    require(len(pcm) == FRAMES * 8, "unexpected stereo Float32 length")

    def source(i):
        return ((i * 73 + 188) % 1009 - 504) / 1024

    peak = 0
    for i, (left, right) in enumerate(struct.iter_unpack("<ff", pcm), WARMUP * BLOCK):
        if not (abs(left) < 1 and abs(right) < 1):
            raise ValueError(f"nonfinite or clipped frame {i}")
        peak = max(peak, abs(left), abs(right))
        if case in ("sparse", "nested"):
            clip, pos = divmod(i, 500)
            dry = source(i) if case == "nested" else 0
            expected = source(clip * 17 + pos) if pos < 200 else dry
        elif case in ("dense", "near-dense"):
            expected = source(i + 255 * 17)
        elif case == "offsets":
            expected = source(i % 175 + 11) + source(i % 175 + 4999825)
        elif case == "routing":
            if i > 36000:
                continue  # subsequent effect feedback checked by exact scan identity
            expected = {24000: 0.5, 36000: 0.125}.get(i, 0.)
        else:
            continue
        if abs(left - expected) > 1e-6 or abs(right) > 1e-6:
            raise ValueError(f"{case} frame {i}: {(left, right)} expected {(expected, 0)}")
    require(peak > 0, "silent run")
    return hashlib.sha256(pcm).hexdigest()


def summarize(row, calls):
    ns = row["ns"]
    require(len(ns) == calls and all(type(x) is int and x > 0 for x in ns), "timings")
    require(type(row["elapsed_ns"]) is int and row["elapsed_ns"] >= sum(ns), "elapsed")
    require(type(row["xruns"]) is int and 0 <= row["xruns"] <= calls, "xruns")
    require(row["rss_kib"] is None or (type(row["rss_kib"]) is int and row["rss_kib"] > 0), "RSS")
    ordered = sorted(ns)
    result = {k: v for k, v in row.items() if k != "ns"}
    for p in (50, 95, 99):
        result[f"p{p}_ns"] = ordered[math.ceil(calls*p/100)-1]
    frames = calls * BLOCK
    result.update(max_ns=max(ns), misses=sum(x*RATE > BLOCK*10**9 for x in ns),
                  frames=frames, mean_pct=100*sum(ns)*RATE/(10**9*frames))
    return result


def expected_reads(case, calls):
    # Each mono clip hit reads one channel per non-empty segment. Counting is
    # independent of the renderer, including half-open ends and loop splits.
    starts = range(WARMUP*BLOCK, (WARMUP+calls)*BLOCK, BLOCK)
    if case in ("dense", "near-dense"):
        return 256*calls
    if case in ("sparse", "nested"):
        return sum(t % 500 < 200 or t % 500 + BLOCK > 500 for t in starts) + (case == "nested")*calls
    if case == "offsets":
        return 2 * sum(1 + (t % 175 + BLOCK - 1)//175 for t in starts)
    if case == "routing":
        return 5 * sum(t < 25000 and t+BLOCK > 24000 for t in starts)
    return calls * (int(case[4:]) if case.startswith("wide") else 1)


def compare(case, rows):
    require(case in CASES and len(rows) >= 10 and len(rows) % 2 == 0, "incomplete pairs")
    lookup = {"sparse": "Indexed", "nested": "Indexed", "near-dense": "Indexed",
              "dense": "Dense"}.get(case, "Small")
    for key in ("fixture", "pcm"):
        require(re.fullmatch("[0-9a-f]{64}", rows[0][key]), f"bad digest {key}")
    calls = len(rows[0]["ns"])
    require(calls in (256, CALLS), "unsupported duration")
    hits = expected_reads(case, calls)
    runs, changes, misses, xruns = [], [], [], []
    for i, row in enumerate(rows):
        mode = ("scan", "index", "index", "scan")[i % 4]
        for key, value in dict(SETTINGS, case=case, pair=i//2, mode=mode,
                               hits=hits,
                               installs={"edits": calls//8, "retire-full": 1}.get(case, 0),
                               lookup=lookup if mode == "index" else "Scan",
                               retire_peak={"edits": 3, "retire-full": 2}.get(case, 0)).items():
            require(type(row[key]) is type(value) and row[key] == value, f"{case} run {i}: {key}")
        for key in ("fixture", "pcm"):
            require(row[key] == rows[0][key], f"{case} run {i}: mismatch {key}")
        check_fault(case, row["plan_misses"], row["starvation"], row["worker_misses"])
        runs.append(summarize(row, calls))
        if i % 2:
            a, b = runs[-2:]
            if a["mode"] != "scan":
                a, b = b, a
            changes.append(100 * (a["p99_ns"] - b["p99_ns"]) / a["p99_ns"])
            misses.append(b["misses"] - a["misses"])
            xruns.append(b["xruns"] - a["xruns"])
    # Pre-declared worker trial bounds. No worker or device eligibility here.
    bound = 15 if case in ("wide32", "wide64") else -5
    positive_misses = sum(max(0, n) for n in misses)
    positive_xruns = sum(max(0, n) for n in xruns)
    dropouts = positive_misses > 0 or positive_xruns > 0
    balanced = len(changes) % 2 == 0  # strict AB/BA order checked above
    blockers = []
    if not balanced or len(changes) < MIN_PAIRS:
        blockers.append("need at least six balanced pairs")
    if calls < CALLS:
        blockers.append("short trial")
    if case not in FULL_ORACLES:
        blockers.append("missing independent oracle")
    if dropouts:
        blockers.append("additional misses or xruns")
    if min(changes) < bound:
        blockers.append("p99 bound")
    return dict(runs=runs, paired_pct=changes, median_pct=statistics.median(changes),
                worst_pair=changes.index(min(changes)), worst_regression_pct=max(0, -min(changes)),
                miss_deltas=misses, xrun_deltas=xruns, positive_misses=positive_misses,
                positive_xruns=positive_xruns, balanced=balanced, blockers=blockers,
                noisy=min(changes) < bound <= max(changes), new_dropouts=dropouts,
                below_bound=min(changes) < bound, bound_pct=bound)


def _detect_cpu():
    cpu = platform.processor() or platform.machine()
    if Path("/proc/cpuinfo").exists():
        cpu = next((s.partition(":")[2].strip() for s in Path("/proc/cpuinfo").read_text().splitlines()
                    if s.startswith("model name")), cpu)
    return cpu


def _file_identity(path):
    data = path.read_bytes()
    return hashlib.sha256(data).hexdigest(), len(data)


def _normalize_bounds(bounds):
    effective = dict(DEFAULT_REGRESSION_BOUNDS)
    if bounds is not None:
        unknown = set(bounds) - set(DEFAULT_REGRESSION_BOUNDS)
        require(not unknown, f"unknown regression bounds: {sorted(unknown)}")
        for key, value in bounds.items():
            if value is not None:
                require(isinstance(value, (int, float)) and not isinstance(value, bool)
                        and math.isfinite(value), f"invalid bound for {key}")
                value = float(value)
            effective[key] = value
    return effective


def _metric_summary(paired_runs, key):
    base_vals = [a[key] for a, _ in paired_runs]
    cand_vals = [b[key] for _, b in paired_runs]
    pct = [100.0 * (a - b) / a for a, b in zip(base_vals, cand_vals)]
    worst = min(pct)
    return dict(paired_pct=pct, median_pct=statistics.median(pct),
                worst_pair=pct.index(worst), worst_regression_pct=max(0.0, -worst),
                baseline_median_ns=statistics.median(base_vals),
                candidate_median_ns=statistics.median(cand_vals))


def _rss_summary(paired_runs):
    base_vals = [a["rss_kib"] for a, _ in paired_runs]
    cand_vals = [b["rss_kib"] for _, b in paired_runs]
    if all(v is None for v in base_vals + cand_vals):
        return dict(available=False, reason="rss_kib absent")
    if any(v is None for v in base_vals + cand_vals):
        return dict(available=False, reason="rss_kib absent on one or more runs")
    deltas = [b - a for a, b in zip(base_vals, cand_vals)]
    pct = [100.0 * (a - b) / a for a, b in zip(base_vals, cand_vals)]
    worst = min(pct)
    return dict(available=True, deltas_kib=deltas, paired_pct=pct,
                median_delta_kib=statistics.median(deltas), max_delta_kib=max(deltas),
                worst_pair=pct.index(worst), worst_regression_pct=max(0.0, -worst),
                baseline_median_kib=statistics.median(base_vals),
                candidate_median_kib=statistics.median(cand_vals))


def _validate_provenance(raw):
    values = {}
    missing = []
    for key, pattern, desc in PROVENANCE_SPECS:
        val = raw.get(key)
        if val is None or val == "":
            values[key] = ""
            missing.append(key)
        else:
            require(type(val) is str and bool(re.fullmatch(pattern, val)),
                    f"invalid {key}: expected {desc}")
            values[key] = val
    return values, missing


def compare_revisions(case, rows, *, mode="index", interleaved=True, bounds=None):
    require(case in CASES and mode in ("scan", "index"), "invalid case or mode")
    require(type(interleaved) is bool, "interleaved must be a boolean")
    require(len(rows) >= 10 and len(rows) % 2 == 0, "incomplete pairs")
    effective_bounds = _normalize_bounds(bounds)
    lookup = {"sparse": "Indexed", "nested": "Indexed", "near-dense": "Indexed",
              "dense": "Dense"}.get(case, "Small")
    for key in ("fixture", "pcm"):
        require(re.fullmatch("[0-9a-f]{64}", rows[0][key]), f"bad digest {key}")
    calls = len(rows[0]["ns"])
    require(calls in (256, CALLS), "unsupported duration")
    hits = expected_reads(case, calls)
    runs, paired_runs = [], []
    for i, row in enumerate(rows):
        role = (("baseline", "candidate", "candidate", "baseline")[i % 4]
                if interleaved else ("baseline", "candidate")[i % 2])
        for key, value in dict(SETTINGS, case=case, pair=i // 2, mode=mode, role=role,
                               hits=hits,
                               installs={"edits": calls // 8, "retire-full": 1}.get(case, 0),
                               lookup=lookup if mode == "index" else "Scan",
                               retire_peak={"edits": 3, "retire-full": 2}.get(case, 0)).items():
            require(key in row and type(row[key]) is type(value) and row[key] == value,
                    f"{case} run {i}: {key}")
        for key in ("fixture", "pcm"):
            require(row[key] == rows[0][key], f"{case} run {i}: mismatch {key}")
        check_fault(case, row["plan_misses"], row["starvation"], row["worker_misses"])
        runs.append(summarize(row, calls))
        if i % 2:
            a, b = runs[-2:]
            if a["role"] != "baseline":
                a, b = b, a
            paired_runs.append((a, b))
    metrics = {m: _metric_summary(paired_runs, f"{m}_ns") for m in ("p50", "p95", "p99", "max")}
    rss = _rss_summary(paired_runs)
    misses = [b["misses"] - a["misses"] for a, b in paired_runs]
    xruns = [b["xruns"] - a["xruns"] for a, b in paired_runs]
    positive_misses = sum(max(0, n) for n in misses)
    positive_xruns = sum(max(0, n) for n in xruns)
    dropouts = positive_misses > 0 or positive_xruns > 0
    balanced = interleaved and (len(paired_runs) % 2 == 0)
    methodology_blockers = []
    if not interleaved:
        methodology_blockers.append("non-interleaved archives (ordering bias uncontrolled)")
    if len(paired_runs) < MIN_PAIRS or (interleaved and not balanced):
        methodology_blockers.append("need at least six balanced pairs")
    if calls < CALLS:
        methodology_blockers.append("short trial")
    oracle_blockers = ["missing independent oracle"] if case not in FULL_ORACLES else []
    regression_blockers = []
    if dropouts:
        regression_blockers.append("additional misses or xruns")
    for m in ("p50", "p95", "p99", "max"):
        bound = effective_bounds[m]
        if bound is not None and min(metrics[m]["paired_pct"]) < bound:
            regression_blockers.append(f"{m} regression bound")
    rss_bound = effective_bounds["rss"]
    if rss_bound is not None and rss["available"] and min(rss["paired_pct"]) < rss_bound:
        regression_blockers.append("rss regression bound")
    blockers = methodology_blockers + oracle_blockers + regression_blockers
    p99 = metrics["p99"]
    p99_bound = effective_bounds["p99"]
    p99_below = p99_bound is not None and min(p99["paired_pct"]) < p99_bound
    noisy = p99_below and max(p99["paired_pct"]) >= p99_bound
    return dict(runs=runs, paired_pct=p99["paired_pct"], median_pct=p99["median_pct"],
                worst_pair=p99["worst_pair"], worst_regression_pct=p99["worst_regression_pct"],
                metrics=metrics, rss=rss, miss_deltas=misses, xrun_deltas=xruns,
                positive_misses=positive_misses, positive_xruns=positive_xruns,
                interleaved=interleaved, balanced=balanced,
                methodology_blockers=methodology_blockers,
                regression_blockers=regression_blockers, blockers=blockers,
                regression_detected=bool(regression_blockers), noisy=noisy,
                new_dropouts=dropouts, below_bound=p99_below, bounds=effective_bounds)


def collect(probe, revision, power, pairs):
    require(pairs >= MIN_PAIRS and pairs % 2 == 0, "need even pair count >= 6")
    require(re.fullmatch("[a-f0-9]{40}", revision), "give the full probe build SHA")
    cpu = _detect_cpu()
    binary, _ = _file_identity(probe)
    raw = dict(revision=revision, probe=binary, power=power, os=platform.platform(), cpu=cpu,
               pairs=pairs, profile="release", driver="unpaced", cases={})
    for case in CASES:
        rows = []
        for pair in range(pairs):
            for mode in ("scan", "index")[::1 if pair % 2 == 0 else -1]:
                data = subprocess.check_output([probe.resolve(), "matrix", case, mode], timeout=60)
                header, pcm = data.split(b"\n", 1)
                row = json.loads(header)
                require((row["case"], row["mode"]) == (case, mode), "wrong run")
                rows.append(dict(row, pair=pair, pcm=check_audio(case, pcm)))
        raw["cases"][case] = rows
        print(case, "captured", flush=True)
    require(_file_identity(probe)[0] == binary, "probe changed")
    return raw


def collect_regression(baseline_probe, candidate_probe, baseline_revision, candidate_revision,
                       power, pairs, mode="index"):
    require(pairs >= MIN_PAIRS and pairs % 2 == 0, "need even pair count >= 6")
    require(mode in ("scan", "index"), "mode must be scan or index")
    require(re.fullmatch("[a-f0-9]{40}", baseline_revision), "give the full baseline build SHA")
    require(re.fullmatch("[a-f0-9]{40}", candidate_revision), "give the full candidate build SHA")
    cpu = _detect_cpu()
    base_sha, base_size = _file_identity(baseline_probe)
    cand_sha, cand_size = _file_identity(candidate_probe)
    probes = dict(baseline=baseline_probe.resolve(), candidate=candidate_probe.resolve())
    raw = dict(kind="cross-revision", interleaved=True, mode=mode,
               baseline_revision=baseline_revision, candidate_revision=candidate_revision,
               baseline_probe=base_sha, candidate_probe=cand_sha,
               baseline_probe_bytes=base_size, candidate_probe_bytes=cand_size,
               power=power, os=platform.platform(), cpu=cpu,
               pairs=pairs, profile="release", driver="unpaced", cases={})
    for case in CASES:
        rows = []
        for pair in range(pairs):
            order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
            for role in order:
                data = subprocess.check_output([probes[role], "matrix", case, mode], timeout=60)
                header, pcm = data.split(b"\n", 1)
                row = json.loads(header)
                require((row["case"], row["mode"]) == (case, mode), "wrong run")
                rows.append(dict(row, pair=pair, role=role, pcm=check_audio(case, pcm)))
        raw["cases"][case] = rows
        print(case, "captured", flush=True)
    require(_file_identity(baseline_probe)[0] == base_sha, "baseline probe changed")
    require(_file_identity(candidate_probe)[0] == cand_sha, "candidate probe changed")
    return raw


def analyze(raw):
    cases = raw["cases"]
    require(set(cases) == set(CASES), "incomplete matrix")
    require(all(len(rows) == 2*raw["pairs"] for rows in cases.values()), "missing pair")
    results = {case: compare(case, cases[case]) for case in CASES}
    for case in ("edits", "retire-full"):
        require(cases[case][0]["pcm"] == cases["wide1"][0]["pcm"], "state continuity")
    return dict(results=results, decision="opt-in only", promotion_allowed=False,
                pending=["independent nonlinear and feedback-tail oracle", "workers", "streaming", "device"])


def pair_archives(baseline_raw, candidate_raw, mode="index"):
    require(mode in ("scan", "index"), "mode must be scan or index")
    for label, raw in (("baseline", baseline_raw), ("candidate", candidate_raw)):
        require(isinstance(raw, dict) and "cases" in raw, f"invalid {label} archive")
        require(set(raw["cases"]) == set(CASES), f"incomplete {label} matrix")
    cases = {}
    pair_count = None
    for case in CASES:
        base_rows = [r for r in baseline_raw["cases"][case] if r.get("mode") == mode]
        cand_rows = [r for r in candidate_raw["cases"][case] if r.get("mode") == mode]
        require(len(base_rows) == len(cand_rows) and len(base_rows) >= 5,
                f"{case}: mismatched or insufficient {mode} runs ({len(base_rows)} vs {len(cand_rows)})")
        if pair_count is None:
            pair_count = len(base_rows)
        else:
            require(len(base_rows) == pair_count, f"{case}: inconsistent pair count")
        combined = []
        for idx, (b_row, c_row) in enumerate(zip(base_rows, cand_rows)):
            combined.append(dict(b_row, pair=idx, role="baseline"))
            combined.append(dict(c_row, pair=idx, role="candidate"))
        cases[case] = combined
    env_mismatches = {}
    for key in ("os", "cpu", "power", "profile", "driver"):
        if baseline_raw.get(key) != candidate_raw.get(key):
            env_mismatches[key] = dict(baseline=baseline_raw.get(key), candidate=candidate_raw.get(key))
    return dict(kind="cross-revision", interleaved=False, mode=mode,
                baseline_revision=baseline_raw.get("revision", ""),
                candidate_revision=candidate_raw.get("revision", ""),
                baseline_probe=baseline_raw.get("probe", ""),
                candidate_probe=candidate_raw.get("probe", ""),
                pairs=pair_count, environment_mismatches=env_mismatches, cases=cases)


def analyze_regression(raw, bounds=None):
    require(isinstance(raw, dict) and raw.get("kind") == "cross-revision",
            "expected cross-revision raw trial")
    mode = raw.get("mode")
    require(mode in ("scan", "index"), "invalid mode")
    require("interleaved" in raw and type(raw["interleaved"]) is bool,
            "interleaved must be a boolean")
    interleaved = raw["interleaved"]
    provenance, missing_provenance = _validate_provenance(raw)
    require("pairs" in raw and type(raw["pairs"]) is int and raw["pairs"] > 0, "invalid pairs")
    cases = raw.get("cases")
    require(isinstance(cases, dict) and set(cases) == set(CASES), "incomplete matrix")
    require(all(len(rows) == 2 * raw["pairs"] for rows in cases.values()), "missing pair")
    results = {case: compare_revisions(case, cases[case], mode=mode,
                                       interleaved=interleaved, bounds=bounds)
               for case in CASES}
    for case in ("edits", "retire-full"):
        require(cases[case][0]["pcm"] == cases["wide1"][0]["pcm"], "state continuity")
    env_mismatches = raw.get("environment_mismatches") or {}
    limitations = [
        "Unpaced serial/resident driver; makes no physical audio device, worker-thread, or streaming claims.",
        "Independent sample-domain oracle covers sparse, nested, dense, near-dense, and offsets; nonlinear/feedback cases rely on exact PCM identity.",
    ]
    ordering_bias = None
    if not interleaved:
        ordering_bias = ORDERING_BIAS_LIMITATION
        limitations.insert(0, ORDERING_BIAS_LIMITATION)
    if missing_provenance:
        limitations.append(
            f"Missing revision/probe provenance: {', '.join(missing_provenance)}"
        )
    if env_mismatches:
        limitations.append(f"Environment metadata mismatch between baseline and candidate archives: {sorted(env_mismatches)}")
    regression_detected = any(r["regression_detected"] for r in results.values())
    methodology_valid = (
        interleaved
        and not env_mismatches
        and not missing_provenance
        and all(not r["methodology_blockers"] for r in results.values())
    )
    if regression_detected:
        decision = "regression"
    elif not methodology_valid:
        decision = "inconclusive"
    else:
        decision = "no-regression"
    return dict(kind="cross-revision", mode=mode, interleaved=interleaved,
                baseline_revision=provenance["baseline_revision"],
                candidate_revision=provenance["candidate_revision"],
                baseline_probe=provenance["baseline_probe"],
                candidate_probe=provenance["candidate_probe"],
                missing_provenance=missing_provenance,
                environment_mismatches=env_mismatches,
                ordering_bias_limitation=ordering_bias,
                limitations=limitations, results=results,
                regression_detected=regression_detected,
                methodology_valid=methodology_valid, decision=decision)


def analyze_archives(baseline_path, candidate_path, mode="index", bounds=None):
    base_raw, base_digest = read_trial(baseline_path)
    cand_raw, cand_digest = read_trial(candidate_path)
    paired = pair_archives(base_raw, cand_raw, mode=mode)
    report = analyze_regression(paired, bounds=bounds)
    return dict(report, baseline_raw_sha256=base_digest, candidate_raw_sha256=cand_digest)


def archive(path, raw):
    data = json.dumps(raw, allow_nan=False).encode()
    with path.open("xb") as out:
        out.write(data)
    with Path(str(path) + ".sha256").open("x") as out:
        print(hashlib.sha256(data).hexdigest(), file=out)


def read_trial(path):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    require(digest == Path(str(path) + ".sha256").read_text().strip(), "raw checksum mismatch")
    return json.loads(data), digest


def _run_regress_cli(argv):
    parser = argparse.ArgumentParser(
        prog="matrix.py regress",
        description="Cross-revision performance regression comparison (live interleaved probes or archived raw trials).",
    )
    parser.add_argument("report", type=Path, help="new regression summary JSON path")
    parser.add_argument("--raw", type=Path, help="interleaved cross-revision raw JSON path (new for live collection, existing for reanalysis)")
    parser.add_argument("--baseline-probe", type=Path, help="baseline release rizz-perf executable")
    parser.add_argument("--candidate-probe", type=Path, help="candidate release rizz-perf executable")
    parser.add_argument("--baseline-revision", default="")
    parser.add_argument("--candidate-revision", default="")
    parser.add_argument("--baseline-raw", type=Path, help="existing checksummed baseline raw JSON archive (non-interleaved)")
    parser.add_argument("--candidate-raw", type=Path, help="existing checksummed candidate raw JSON archive (non-interleaved)")
    parser.add_argument("--mode", choices=("index", "scan"), default="index")
    parser.add_argument("--power", default="unknown")
    parser.add_argument("--pairs", type=int, default=MIN_PAIRS)
    parser.add_argument("--p50-bound", type=float, default=DEFAULT_REGRESSION_BOUNDS["p50"])
    parser.add_argument("--p95-bound", type=float, default=DEFAULT_REGRESSION_BOUNDS["p95"])
    parser.add_argument("--p99-bound", type=float, default=DEFAULT_REGRESSION_BOUNDS["p99"])
    parser.add_argument("--max-bound", type=float, default=DEFAULT_REGRESSION_BOUNDS["max"])
    parser.add_argument("--rss-bound", type=float, default=DEFAULT_REGRESSION_BOUNDS["rss"])
    args = parser.parse_args(argv)
    bounds = dict(p50=args.p50_bound, p95=args.p95_bound, p99=args.p99_bound,
                  max=args.max_bound, rss=args.rss_bound)
    has_probes = bool(args.baseline_probe or args.candidate_probe)
    has_archives = bool(args.baseline_raw or args.candidate_raw)
    require(not (has_probes and has_archives), "choose live probes or archived raw trials, not both")
    if has_archives:
        require(args.baseline_raw and args.candidate_raw, "provide both --baseline-raw and --candidate-raw")
        require(not args.raw, "--raw is not used with --baseline-raw/--candidate-raw")
        report = analyze_archives(args.baseline_raw, args.candidate_raw, mode=args.mode, bounds=bounds)
    else:
        require(args.raw is not None, "provide --raw for live collection or reanalysis")
        if has_probes:
            require(args.baseline_probe and args.candidate_probe,
                    "provide both --baseline-probe and --candidate-probe")
            require(not args.raw.exists() and not Path(str(args.raw) + ".sha256").exists(), "archive exists")
            archive(args.raw, collect_regression(
                args.baseline_probe, args.candidate_probe,
                args.baseline_revision, args.candidate_revision,
                args.power, args.pairs, mode=args.mode,
            ))
        raw, digest = read_trial(args.raw)
        report = dict(analyze_regression(raw, bounds=bounds), raw_sha256=digest)
    with args.report.open("x") as out:
        json.dump(report, out, allow_nan=False, indent=2)
    for name, res in report["results"].items():
        rss_str = (f"rss_delta={res['rss']['median_delta_kib']:+.0f}KiB"
                   if res["rss"]["available"] else "rss=n/a")
        print(f"{name}: p50={res['metrics']['p50']['median_pct']:+.2f}% "
              f"p95={res['metrics']['p95']['median_pct']:+.2f}% "
              f"p99={res['metrics']['p99']['median_pct']:+.2f}% "
              f"(worst_reg={res['worst_regression_pct']:.2f}% pair {res['worst_pair']}) "
              f"max={res['metrics']['max']['median_pct']:+.2f}% {rss_str} "
              f"extra_misses={res['positive_misses']} extra_xruns={res['positive_xruns']} "
              f"blockers={res['blockers']}")
    if report["ordering_bias_limitation"]:
        print("LIMITATION:", report["ordering_bias_limitation"])
    if report["missing_provenance"]:
        print("LIMITATION: Missing revision/probe provenance:",
              ", ".join(report["missing_provenance"]))
    print(report["decision"])
    return report


def main(argv=None):
    args_list = list(sys.argv[1:] if argv is None else argv)
    if args_list and args_list[0] == "regress":
        return _run_regress_cli(args_list[1:])
    parser = argparse.ArgumentParser(
        description=__doc__ + " Use `matrix.py regress -h` for cross-revision comparison.",
    )
    parser.add_argument("raw", type=Path, help="new raw JSON path or existing file for reanalysis")
    parser.add_argument("report", type=Path, help="new summary JSON path")
    parser.add_argument("--probe", type=Path, help="release rizz-perf executable; omit for reanalysis")
    parser.add_argument("--revision", default="")
    parser.add_argument("--power", default="unknown")
    parser.add_argument("--pairs", type=int, default=MIN_PAIRS)
    args = parser.parse_args(args_list)
    if args.probe:
        require(not args.raw.exists() and not Path(str(args.raw) + ".sha256").exists(), "archive exists")
        archive(args.raw, collect(args.probe, args.revision, args.power, args.pairs))
    raw, digest = read_trial(args.raw)
    report = dict(analyze(raw), raw_sha256=digest)
    with args.report.open("x") as out:
        json.dump(report, out, allow_nan=False, indent=2)
    for name, metrics in report["results"].items():
        print(f"{name}: paired p99 improvement {metrics['median_pct']:.2f}% "
              f"worst regression={metrics['worst_regression_pct']:.2f}% (pair {metrics['worst_pair']}) "
              f"extra misses={metrics['positive_misses']} extra xruns={metrics['positive_xruns']} "
              f"blockers={metrics['blockers']}")
    print(report["decision"])
    return report


if __name__ == "__main__":
    main()
