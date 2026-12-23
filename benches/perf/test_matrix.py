"""Independent Q2 comparator mutations. No engine required."""
import io
import json
import os
from pathlib import Path
import stat
import struct
import tempfile
import unittest
from contextlib import redirect_stdout

import matrix


def runs(case="near-dense", pairs=5, calls=256):
    rows = []
    for pair in range(pairs):
        for mode in ("scan", "index")[::1 if pair % 2 == 0 else -1]:
            rows.append(dict(case=case, pair=pair, mode=mode, seed=188,
                             rate=48000, block=256, channels=2, warmup=32,
                             workers=0, starvation=None, worker_misses=None,
                             lookup=("Small" if case == "deep" else "Indexed") if mode == "index" else "Scan",
                             fixture="f" * 64, pcm="a" * 64, hits=calls if case == "deep" else 256*calls,
                             xruns=0, plan_misses=0, retire_peak=0, installs=0,
                             elapsed_ns=10**9, rss_kib=None,
                             ns=[1000 if mode == "scan" else 800] * calls))
    return rows


class Comparison(unittest.TestCase):
    def test_deep_balanced_pairs_do_not_cancel_regressions(self):
        rows = runs("deep", 6, 1024)
        # AB gains three deadlines, BA loses two and regresses despite a good median.
        rows[0]["ns"][:3] = [6000000]*3
        rows[2]["ns"] = [1200]*1022 + [6000000]*2
        rows[2]["xruns"] = 1
        result = matrix.compare("deep", rows)
        self.assertEqual(result["median_pct"], 20)
        self.assertEqual(result["worst_regression_pct"], 20)
        self.assertEqual(result["worst_pair"], 1)
        self.assertEqual(result["positive_misses"], 2)
        self.assertEqual(result["positive_xruns"], 1)
        self.assertEqual(result["miss_deltas"], [-3, 2, 0, 0, 0, 0])
        self.assertIn("missing independent oracle", result["blockers"])
        self.assertIn("additional misses or xruns", result["blockers"])
        self.assertIn("p99 bound", result["blockers"])

    def test_duration_balance_and_order(self):
        for pairs, calls in ((5, 256), (6, 256), (7, 1024), (6, 1024), (8, 1024)):
            result = matrix.compare("near-dense", runs(pairs=pairs, calls=calls))
            self.assertEqual(result["balanced"], pairs % 2 == 0)
            self.assertEqual(not result["blockers"], calls >= 1024 and pairs % 2 == 0)
        rows = runs(pairs=6, calls=1024)
        rows[2], rows[3] = rows[3], rows[2]
        with self.assertRaises(ValueError):
            matrix.compare("near-dense", rows)

    def test_archive_checksum_and_no_clobber(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "trial.json"
            matrix.archive(raw, {"x": [1]})
            with self.assertRaises(FileExistsError):
                matrix.archive(raw, {})
            self.assertEqual(matrix.read_trial(raw)[0], {"x": [1]})
            raw.write_bytes(b'{"x":[2]}')
            with self.assertRaisesRegex(ValueError, "checksum"):
                matrix.read_trial(raw)

    def test_injected_delay_vectors(self):
        for case, counters in (("late-worker", (0, None, 1)), ("slow-reader", (0, 256, None))):
            audio = [0.25]*256 + [0.125]*256 + [0.5]*256
            matrix.check_delayed_completion(case, counters, audio, True, 0)
            for i, value in ((256, 0.), (511, 0.25), (512, 0.375), (767, 0.875)):
                mutated = audio.copy()
                mutated[i] = value
                with self.assertRaises(ValueError):
                    matrix.check_delayed_completion(case, counters, mutated, True, 0)
            for error, frames in ((False, 0), (True, 256)):
                with self.assertRaises(ValueError):
                    matrix.check_delayed_completion(case, counters, audio, error, frames)

    def test_repeatable_wrong_audio_cannot_override_schedule(self):
        import struct
        # Deterministic silence, shifted first impulse and quiet wrong channel.
        for frame, right in ((0, 0.), (24001, 0.), (24000, 0.01)):
            data = bytearray(262144*8)
            if frame:
                struct.pack_into("<ff", data, (frame-8192)*8, 0.5, right)
                struct.pack_into("<ff", data, (36000-8192)*8, 0.125, 0.)
            with self.assertRaises(ValueError):
                matrix.check_audio("routing", data)

    def test_median_of_paired_changes_not_change_of_medians(self):
        rows = runs()
        for row in rows:
            i = row["pair"]
            series = [100, 200, 300, 400, 500] if row["mode"] == "scan" else [90, 160, 90, 320, 550]
            row["ns"] = [series[i]] * 256
        result = matrix.compare("near-dense", rows)
        self.assertAlmostEqual(result["median_pct"], 20)
        self.assertTrue(result["noisy"])

    def test_tail_and_dropout_never_hidden_by_throughput(self):
        rows = runs()
        rows[1]["ns"][-3:] = [10000, 30000, 6000000]
        rows[1]["xruns"] = 1
        report = matrix.compare("near-dense", rows)
        self.assertEqual(report["runs"][1]["p99_ns"], 10000)
        self.assertEqual(report["runs"][1]["misses"], 1)
        self.assertTrue(report["new_dropouts"])

    def test_unpaired_mismatched_or_stale_data(self):
        for key, value in (("pcm", "b"*64), ("fixture", "b"*64), ("seed", 100),
                           ("pair", 2), ("mode", "scan"), ("lookup", "Dense"),
                           ("rate", 44100), ("block", 512), ("ns", [100]*255),
                           ("ns", [float("nan")]*256), ("hits", 65535)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                rows = runs()
                rows[1][key] = value
                matrix.compare("near-dense", rows)
        with self.assertRaises(ValueError):
            matrix.compare("near-dense", runs()[:-2])

    def test_fault_contracts_are_exact(self):
        # Faults are separate from naturally observed load misses.
        for case, expected in (("retire-full", (1, None, None)),
                               ("slow-reader", (0, 256, None)),
                               ("late-worker", (0, None, 1)),
                               ("sparse", (0, None, None))):
            matrix.check_fault(case, *expected)
            for i in range(3):
                for value in [0, 2, 257]:
                    if expected[i] != value:
                        bad = list(expected)
                        bad[i] = value
                        with self.assertRaises(ValueError):
                            matrix.check_fault(case, *bad)


def revision_rows(case="near-dense", pairs=6, calls=1024, mode="index",
                  interleaved=True, base_ns=1000, cand_ns=1000,
                  base_rss=40000, cand_rss=40000, pcm="a" * 64):
    lookup = {"sparse": "Indexed", "nested": "Indexed", "near-dense": "Indexed",
              "dense": "Dense"}.get(case, "Small")
    hits = matrix.expected_reads(case, calls)
    installs = {"edits": calls // 8, "retire-full": 1}.get(case, 0)
    retire_peak = {"edits": 3, "retire-full": 2}.get(case, 0)
    plan_misses = 1 if case == "retire-full" else 0
    rows = []
    for pair in range(pairs):
        order = (("baseline", "candidate") if (not interleaved or pair % 2 == 0)
                 else ("candidate", "baseline"))
        for role in order:
            ns_val = base_ns if role == "baseline" else cand_ns
            rss_val = base_rss if role == "baseline" else cand_rss
            rows.append(dict(
                case=case, pair=pair, mode=mode, role=role, seed=188,
                rate=48000, block=256, channels=2, warmup=32, workers=0,
                starvation=None, worker_misses=None,
                lookup=lookup if mode == "index" else "Scan",
                fixture="f" * 64, pcm=pcm, hits=hits, xruns=0,
                plan_misses=plan_misses, retire_peak=retire_peak,
                installs=installs, elapsed_ns=10**9, rss_kib=rss_val,
                ns=[ns_val] * calls,
            ))
    return rows


def single_probe_archive(revision, probe_sha, pairs=6, calls=1024,
                         index_ns=1000, rss_kib=40000, env_overrides=None):
    cases = {}
    for case in matrix.CASES:
        lookup = {"sparse": "Indexed", "nested": "Indexed", "near-dense": "Indexed",
                  "dense": "Dense"}.get(case, "Small")
        hits = matrix.expected_reads(case, calls)
        installs = {"edits": calls // 8, "retire-full": 1}.get(case, 0)
        retire_peak = {"edits": 3, "retire-full": 2}.get(case, 0)
        plan_misses = 1 if case == "retire-full" else 0
        pcm = "c" * 64 if case in ("wide1", "edits", "retire-full") else "a" * 64
        rows = []
        for pair in range(pairs):
            for mode in ("scan", "index")[::1 if pair % 2 == 0 else -1]:
                ns_val = index_ns if mode == "index" else 1200
                rows.append(dict(
                    case=case, pair=pair, mode=mode, seed=188,
                    rate=48000, block=256, channels=2, warmup=32, workers=0,
                    starvation=None, worker_misses=None,
                    lookup=lookup if mode == "index" else "Scan",
                    fixture="f" * 64, pcm=pcm, hits=hits, xruns=0,
                    plan_misses=plan_misses, retire_peak=retire_peak,
                    installs=installs, elapsed_ns=10**9, rss_kib=rss_kib,
                    ns=[ns_val] * calls,
                ))
        cases[case] = rows
    raw = dict(revision=revision, probe=probe_sha, power="ac",
               os="Linux-test", cpu="TestCPU", pairs=pairs,
               profile="release", driver="unpaced", cases=cases)
    if env_overrides:
        raw.update(env_overrides)
    return raw


def _write_oracle_pcm_dir(pcm_dir):
    frames = matrix.FRAMES
    start = matrix.WARMUP * matrix.BLOCK

    def source(i):
        return ((i * 73 + 188) % 1009 - 504) / 1024.0

    for name in ("sparse", "nested", "dense", "offsets", "routing", "other"):
        pcm = bytearray(frames * 8)
        if name in ("sparse", "nested"):
            for idx in range(frames):
                i = idx + start
                clip, pos = divmod(i, 500)
                dry = source(i) if name == "nested" else 0.0
                val = source(clip * 17 + pos) if pos < 200 else dry
                struct.pack_into("<ff", pcm, idx * 8, val, 0.0)
        elif name == "dense":
            for idx in range(frames):
                i = idx + start
                struct.pack_into("<ff", pcm, idx * 8, source(i + 255 * 17), 0.0)
        elif name == "offsets":
            for idx in range(frames):
                i = idx + start
                val = source(i % 175 + 11) + source(i % 175 + 4999825)
                struct.pack_into("<ff", pcm, idx * 8, val, 0.0)
        elif name == "routing":
            struct.pack_into("<ff", pcm, (24000 - start) * 8, 0.5, 0.0)
            struct.pack_into("<ff", pcm, (36000 - start) * 8, 0.125, 0.0)
        else:
            struct.pack_into("<ff", pcm, 0, 0.25, 0.0)
        (pcm_dir / f"{name}.pcm").write_bytes(pcm)


def write_fake_probe(path, pcm_dir, *, ns_by_case=None, rss_by_case=None, corrupt_case=None):
    script = f"""#!/usr/bin/env python3
import json, pathlib, struct, sys
_, cmd, case, mode = sys.argv
assert cmd == "matrix"
BLOCK, WARMUP, CALLS = 256, 32, 1024
PCM_DIR = pathlib.Path({repr(str(pcm_dir))})
NS_BY_CASE = {repr(ns_by_case or {})}
RSS_BY_CASE = {repr(rss_by_case or {})}
CORRUPT_CASE = {repr(corrupt_case)}
lookup = {{"sparse": "Indexed", "nested": "Indexed", "near-dense": "Indexed", "dense": "Dense"}}.get(case, "Small")
starts = range(WARMUP * BLOCK, (WARMUP + CALLS) * BLOCK, BLOCK)
if case in ("dense", "near-dense"):
    hits = 256 * CALLS
elif case in ("sparse", "nested"):
    hits = sum(t % 500 < 200 or t % 500 + BLOCK > 500 for t in starts) + (case == "nested") * CALLS
elif case == "offsets":
    hits = 2 * sum(1 + (t % 175 + BLOCK - 1) // 175 for t in starts)
elif case == "routing":
    hits = 5 * sum(t < 25000 and t + BLOCK > 24000 for t in starts)
else:
    hits = CALLS * (int(case[4:]) if case.startswith("wide") else 1)
ns_val = NS_BY_CASE.get(case, 1000)
rss_val = RSS_BY_CASE.get(case, 40000)
row = dict(
    case=case, mode=mode, seed=188, rate=48000, block=BLOCK, channels=2,
    warmup=WARMUP, workers=0, starvation=None, worker_misses=None,
    lookup=lookup if mode == "index" else "Scan", fixture="f" * 64,
    hits=hits, xruns=0, plan_misses=1 if case == "retire-full" else 0,
    retire_peak={{"edits": 3, "retire-full": 2}}.get(case, 0),
    installs={{"edits": CALLS // 8, "retire-full": 1}}.get(case, 0),
    elapsed_ns=ns_val * CALLS + 1000, rss_kib=rss_val, ns=[ns_val] * CALLS,
)
sys.stdout.buffer.write((json.dumps(row) + "\\n").encode())
key = "dense" if case == "near-dense" else (case if case in ("sparse", "nested", "dense", "offsets", "routing") else "other")
pcm = bytearray((PCM_DIR / f"{{key}}.pcm").read_bytes())
if CORRUPT_CASE == case:
    struct.pack_into("<ff", pcm, (24000 - WARMUP * BLOCK) * 8, 0.5, 0.25)
sys.stdout.buffer.write(pcm)
"""
    path.write_text(script)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


class CrossRevisionRegression(unittest.TestCase):
    @staticmethod
    def _balanced_raw(**overrides):
        cases = {}
        for case in matrix.CASES:
            pcm = "c" * 64 if case in ("wide1", "edits", "retire-full") else "a" * 64
            cases[case] = revision_rows(case, pairs=6, calls=1024, pcm=pcm)
        raw = dict(
            kind="cross-revision", interleaved=True, mode="index",
            baseline_revision="1" * 40, candidate_revision="2" * 40,
            baseline_probe="3" * 64, candidate_probe="4" * 64,
            pairs=6, cases=cases,
        )
        raw.update(overrides)
        return raw

    def test_negative_control_interleaved(self):
        raw = self._balanced_raw()
        report = matrix.analyze_regression(raw)
        self.assertEqual(report["decision"], "no-regression")
        self.assertFalse(report["regression_detected"])
        self.assertTrue(report["methodology_valid"])
        self.assertEqual(report["missing_provenance"], [])
        self.assertIsNone(report["ordering_bias_limitation"])
        for case in matrix.FULL_ORACLES:
            res = report["results"][case]
            self.assertEqual(res["blockers"], [])
            self.assertEqual(res["median_pct"], 0.0)
            self.assertEqual(res["worst_regression_pct"], 0.0)
            self.assertEqual(res["rss"]["median_delta_kib"], 0)
            self.assertEqual(res["positive_misses"], 0)
            self.assertEqual(res["positive_xruns"], 0)

    def test_rejects_non_boolean_interleaved(self):
        # String "false" (and other non-bool values or omitted key) must be rejected.
        for bad in ("false", "true", "", 0, 1, None):
            with self.subTest(interleaved=bad):
                with self.assertRaisesRegex(ValueError, "interleaved must be a boolean"):
                    matrix.analyze_regression(self._balanced_raw(interleaved=bad))
                with self.assertRaisesRegex(ValueError, "interleaved must be a boolean"):
                    matrix.compare_revisions("near-dense", revision_rows(), interleaved=bad)

        missing = self._balanced_raw()
        del missing["interleaved"]
        with self.assertRaisesRegex(ValueError, "interleaved must be a boolean"):
            matrix.analyze_regression(missing)

        # Real boolean False still rejects AB/BA interleaved role ordering.
        with self.assertRaisesRegex(ValueError, "role"):
            matrix.analyze_regression(self._balanced_raw(interleaved=False))

    def test_provenance_missing_inconclusive_malformed_rejected_and_same_build_preserved(self):
        all_fields = ("baseline_revision", "candidate_revision",
                      "baseline_probe", "candidate_probe")

        # Removing all four provenance fields cannot yield a clean verdict.
        no_prov = self._balanced_raw()
        for field in all_fields:
            del no_prov[field]
        rep = matrix.analyze_regression(no_prov)
        self.assertFalse(rep["methodology_valid"])
        self.assertFalse(rep["regression_detected"])
        self.assertEqual(rep["decision"], "inconclusive")
        self.assertEqual(rep["missing_provenance"], list(all_fields))
        self.assertTrue(any("provenance" in lim.lower() for lim in rep["limitations"]))

        # Any single missing/empty/None provenance field marks the run inconclusive.
        for field in all_fields:
            for empty_val in ("", None):
                with self.subTest(field=field, empty_val=empty_val):
                    raw = self._balanced_raw(**{field: empty_val})
                    single_rep = matrix.analyze_regression(raw)
                    self.assertFalse(single_rep["methodology_valid"])
                    self.assertEqual(single_rep["decision"], "inconclusive")
                    self.assertEqual(single_rep["missing_provenance"], [field])

        # Missing provenance never masks a real performance regression.
        reg_no_prov = self._balanced_raw()
        for field in all_fields:
            del reg_no_prov[field]
        reg_no_prov["cases"]["dense"][2]["ns"] = [1200] * 1024
        reg_rep = matrix.analyze_regression(reg_no_prov)
        self.assertTrue(reg_rep["regression_detected"])
        self.assertFalse(reg_rep["methodology_valid"])
        self.assertEqual(reg_rep["decision"], "regression")
        self.assertEqual(reg_rep["missing_provenance"], list(all_fields))

        # Malformed provenance values are rejected with ValueError.
        bad_revs = ("deadbeef", "1" * 39, "1" * 41, "A" * 40, "g" * 40, " ", 123, True)
        bad_probes = ("deadbeef", "3" * 63, "3" * 65, "A" * 64, "g" * 64, " ", 456, False)
        for field in ("baseline_revision", "candidate_revision"):
            for bad in bad_revs:
                with self.subTest(field=field, bad=bad):
                    with self.assertRaisesRegex(ValueError, field):
                        matrix.analyze_regression(self._balanced_raw(**{field: bad}))
        for field in ("baseline_probe", "candidate_probe"):
            for bad in bad_probes:
                with self.subTest(field=field, bad=bad):
                    with self.assertRaisesRegex(ValueError, field):
                        matrix.analyze_regression(self._balanced_raw(**{field: bad}))

        # Deliberate same-build A/A control remains valid and clean.
        same_build = self._balanced_raw(
            baseline_revision="a" * 40, candidate_revision="a" * 40,
            baseline_probe="b" * 64, candidate_probe="b" * 64,
        )
        same_rep = matrix.analyze_regression(same_build)
        self.assertTrue(same_rep["methodology_valid"])
        self.assertFalse(same_rep["regression_detected"])
        self.assertEqual(same_rep["decision"], "no-regression")
        self.assertEqual(same_rep["missing_provenance"], [])

        # CLI reanalysis of checksummed archives surfaces missing provenance and rejects string interleaved.
        with tempfile.TemporaryDirectory() as directory:
            d = Path(directory)
            no_prov_path = d / "no_prov.json"
            no_prov_rep = d / "no_prov_rep.json"
            matrix.archive(no_prov_path, no_prov)
            out = io.StringIO()
            with redirect_stdout(out):
                cli_rep = matrix.main(["regress", str(no_prov_rep), "--raw", str(no_prov_path)])
            self.assertEqual(cli_rep["decision"], "inconclusive")
            self.assertFalse(cli_rep["methodology_valid"])
            self.assertIn("LIMITATION:", out.getvalue())

            bad_bool_path = d / "bad_bool.json"
            bad_bool_rep = d / "bad_bool_rep.json"
            matrix.archive(bad_bool_path, self._balanced_raw(interleaved="false"))
            with self.assertRaisesRegex(ValueError, "interleaved must be a boolean"):
                matrix.main(["regress", str(bad_bool_rep), "--raw", str(bad_bool_path)])

            # Non-interleaved archive with malformed revision is rejected.
            arch_bad = d / "arch_bad.json"
            arch_ok = d / "arch_ok.json"
            matrix.archive(arch_bad, single_probe_archive("short", "a" * 64))
            matrix.archive(arch_ok, single_probe_archive("2" * 40, "b" * 64))
            with self.assertRaisesRegex(ValueError, "baseline_revision"):
                matrix.analyze_archives(arch_bad, arch_ok, mode="index")

    def test_detects_p50_p95_p99_max_rss_and_dropout_mutations(self):
        # p50 regression on BA pair 1 while AB pair 0 improves (must not cancel).
        rows = revision_rows("near-dense", pairs=6, calls=1024)
        rows[1]["ns"] = [800] * 1024  # pair 0 candidate improves +20%
        rows[2]["ns"] = [1200] * 1024  # pair 1 (BA) candidate regresses -20%
        res = matrix.compare_revisions("near-dense", rows)
        self.assertTrue(res["regression_detected"])
        self.assertEqual(res["worst_pair"], 1)
        self.assertEqual(res["worst_regression_pct"], 20.0)
        for m in ("p50", "p95", "p99"):
            self.assertIn(f"{m} regression bound", res["regression_blockers"])

        # p95-only regression (top 6% of calls slower; p50 unchanged).
        rows = revision_rows("near-dense", pairs=6, calls=1024)
        rows[2]["ns"] = [1000] * 960 + [1100] * 64
        res = matrix.compare_revisions("near-dense", rows)
        self.assertNotIn("p50 regression bound", res["regression_blockers"])
        self.assertIn("p95 regression bound", res["regression_blockers"])
        self.assertIn("p99 regression bound", res["regression_blockers"])

        # p99-only regression (top 1.5% slower; p50/p95 unchanged).
        rows = revision_rows("near-dense", pairs=6, calls=1024)
        rows[2]["ns"] = [1000] * 1008 + [1100] * 16
        res = matrix.compare_revisions("near-dense", rows)
        self.assertNotIn("p50 regression bound", res["regression_blockers"])
        self.assertNotIn("p95 regression bound", res["regression_blockers"])
        self.assertIn("p99 regression bound", res["regression_blockers"])

        # max-only regression with explicit max bound.
        rows = revision_rows("near-dense", pairs=6, calls=1024)
        rows[2]["ns"] = [1000] * 1023 + [1500]
        res = matrix.compare_revisions("near-dense", rows, bounds={"max": -10.0})
        self.assertEqual(res["regression_blockers"], ["max regression bound"])
        self.assertEqual(res["metrics"]["max"]["worst_regression_pct"], 50.0)

        # RSS regression (>5%).
        rows = revision_rows("near-dense", pairs=6, calls=1024, base_rss=40000, cand_rss=40000)
        rows[2]["rss_kib"] = 44000  # +10% RSS on pair 1 candidate
        res = matrix.compare_revisions("near-dense", rows)
        self.assertEqual(res["regression_blockers"], ["rss regression bound"])
        self.assertEqual(res["rss"]["max_delta_kib"], 4000)
        self.assertEqual(res["rss"]["worst_regression_pct"], 10.0)

        # Extra deadline miss and xrun on candidate.
        rows = revision_rows("near-dense", pairs=6, calls=1024)
        rows[2]["ns"][-1] = 6_000_000
        rows[2]["xruns"] = 1
        res = matrix.compare_revisions("near-dense", rows)
        self.assertTrue(res["new_dropouts"])
        self.assertEqual(res["positive_misses"], 1)
        self.assertEqual(res["positive_xruns"], 1)
        self.assertIn("additional misses or xruns", res["regression_blockers"])

    def test_rejects_broken_interleaving_mismatches_and_bad_bounds(self):
        # Breaking AB/BA role order raises ValueError.
        rows = revision_rows("near-dense", pairs=6, calls=1024, interleaved=True)
        rows[2], rows[3] = rows[3], rows[2]
        with self.assertRaises(ValueError):
            matrix.compare_revisions("near-dense", rows, interleaved=True)

        # Mismatched PCM, fixture, mode, hits, seed, fault counter.
        for key, value in (("pcm", "b" * 64), ("fixture", "b" * 64),
                           ("mode", "scan"), ("hits", 123), ("seed", 99),
                           ("plan_misses", 1)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                bad = revision_rows("near-dense", pairs=6, calls=1024)
                bad[1][key] = value
                matrix.compare_revisions("near-dense", bad)

        # Invalid bounds rejected.
        for bad_bounds in ({"unknown": -5.0}, {"p99": float("nan")}, {"p99": True}):
            with self.assertRaises(ValueError):
                matrix.compare_revisions("near-dense", revision_rows(), bounds=bad_bounds)

        # State continuity violation between edits and wide1.
        cases = {c: revision_rows(c, pairs=6, calls=1024, pcm="c" * 64) for c in matrix.CASES}
        cases["edits"] = revision_rows("edits", pairs=6, calls=1024, pcm="d" * 64)
        with self.assertRaisesRegex(ValueError, "state continuity"):
            matrix.analyze_regression(dict(
                kind="cross-revision", interleaved=True, mode="index",
                pairs=6, cases=cases,
            ))

    def test_archive_comparison_reports_ordering_bias_checksum_and_env_mismatch(self):
        with tempfile.TemporaryDirectory() as directory:
            d = Path(directory)
            base_path = d / "base.json"
            cand_path = d / "cand.json"
            matrix.archive(base_path, single_probe_archive("1" * 40, "a" * 64))
            matrix.archive(cand_path, single_probe_archive("2" * 40, "b" * 64))

            # Identical non-interleaved archives -> inconclusive with ordering-bias limitation.
            report = matrix.analyze_archives(base_path, cand_path, mode="index")
            self.assertFalse(report["interleaved"])
            self.assertFalse(report["regression_detected"])
            self.assertFalse(report["methodology_valid"])
            self.assertEqual(report["decision"], "inconclusive")
            self.assertEqual(report["ordering_bias_limitation"], matrix.ORDERING_BIAS_LIMITATION)
            self.assertIn(matrix.ORDERING_BIAS_LIMITATION, report["limitations"])
            self.assertIn("non-interleaved archives (ordering bias uncontrolled)",
                          report["results"]["sparse"]["methodology_blockers"])

            # Environment mismatch is explicitly surfaced.
            cand_env = d / "cand_env.json"
            matrix.archive(cand_env, single_probe_archive(
                "2" * 40, "b" * 64, env_overrides={"cpu": "OtherCPU", "power": "battery"},
            ))
            env_report = matrix.analyze_archives(base_path, cand_env, mode="index")
            self.assertEqual(set(env_report["environment_mismatches"]), {"cpu", "power"})
            self.assertFalse(env_report["methodology_valid"])

            # Candidate regression in non-interleaved archive -> decision="regression" + ordering-bias warning.
            cand_reg = d / "cand_reg.json"
            matrix.archive(cand_reg, single_probe_archive("2" * 40, "b" * 64, index_ns=1200, rss_kib=45000))
            reg_report = matrix.analyze_archives(base_path, cand_reg, mode="index")
            self.assertTrue(reg_report["regression_detected"])
            self.assertEqual(reg_report["decision"], "regression")
            self.assertIsNotNone(reg_report["ordering_bias_limitation"])
            self.assertIn("p99 regression bound", reg_report["results"]["dense"]["regression_blockers"])
            self.assertIn("rss regression bound", reg_report["results"]["dense"]["regression_blockers"])

            # Checksum tampering on candidate archive is rejected.
            cand_path.write_bytes(cand_path.read_bytes() + b" ")
            with self.assertRaisesRegex(ValueError, "checksum"):
                matrix.analyze_archives(base_path, cand_path, mode="index")

    def test_rss_absent_handled_explicitly(self):
        rows = revision_rows("near-dense", pairs=6, calls=1024, base_rss=None, cand_rss=None)
        res = matrix.compare_revisions("near-dense", rows)
        self.assertFalse(res["rss"]["available"])
        self.assertEqual(res["rss"]["reason"], "rss_kib absent")
        self.assertFalse(res["regression_detected"])

        mixed = revision_rows("near-dense", pairs=6, calls=1024, base_rss=40000, cand_rss=None)
        res_mixed = matrix.compare_revisions("near-dense", mixed)
        self.assertFalse(res_mixed["rss"]["available"])
        self.assertIn("one or more", res_mixed["rss"]["reason"])

    def test_live_interleaved_collection_and_cli_compatibility(self):
        with tempfile.TemporaryDirectory() as directory:
            d = Path(directory)
            pcm_dir = d / "pcm"
            pcm_dir.mkdir()
            _write_oracle_pcm_dir(pcm_dir)
            base_probe = d / "base_probe.py"
            cand_same = d / "cand_same.py"
            cand_slow = d / "cand_slow.py"
            cand_bad_audio = d / "cand_bad_audio.py"
            write_fake_probe(base_probe, pcm_dir)
            write_fake_probe(cand_same, pcm_dir)
            write_fake_probe(cand_slow, pcm_dir, ns_by_case={"dense": 1200}, rss_by_case={"sparse": 46000})
            write_fake_probe(cand_bad_audio, pcm_dir, corrupt_case="routing")

            # Live interleaved negative control via CLI.
            raw_ok = d / "paired_ok.json"
            rep_ok = d / "report_ok.json"
            buf = io.StringIO()
            with redirect_stdout(buf):
                report = matrix.main([
                    "regress", str(rep_ok), "--raw", str(raw_ok),
                    "--baseline-probe", str(base_probe),
                    "--candidate-probe", str(cand_same),
                    "--baseline-revision", "1" * 40,
                    "--candidate-revision", "2" * 40,
                    "--pairs", "6", "--power", "ac", "--mode", "index",
                ])
            self.assertEqual(report["decision"], "no-regression")
            self.assertTrue(report["interleaved"])
            self.assertTrue(Path(str(raw_ok) + ".sha256").exists())
            self.assertEqual(len(report["raw_sha256"]), 64)

            # Reanalysis of interleaved archive via CLI.
            rep_re = d / "report_re.json"
            with redirect_stdout(io.StringIO()):
                re_report = matrix.main(["regress", str(rep_re), "--raw", str(raw_ok)])
            self.assertEqual(re_report["decision"], "no-regression")
            self.assertEqual(re_report["raw_sha256"], report["raw_sha256"])

            # Live interleaved regression via CLI.
            raw_reg = d / "paired_reg.json"
            rep_reg = d / "report_reg.json"
            with redirect_stdout(io.StringIO()):
                reg_report = matrix.main([
                    "regress", str(rep_reg), "--raw", str(raw_reg),
                    "--baseline-probe", str(base_probe),
                    "--candidate-probe", str(cand_slow),
                    "--baseline-revision", "1" * 40,
                    "--candidate-revision", "2" * 40,
                    "--pairs", "6", "--power", "ac",
                ])
            self.assertEqual(reg_report["decision"], "regression")
            self.assertIn("p99 regression bound", reg_report["results"]["dense"]["regression_blockers"])
            self.assertIn("rss regression bound", reg_report["results"]["sparse"]["regression_blockers"])

            # Archive-to-archive CLI prints ordering-bias limitation.
            arch_base = d / "arch_base.json"
            arch_cand = d / "arch_cand.json"
            arch_rep = d / "arch_rep.json"
            matrix.archive(arch_base, single_probe_archive("1" * 40, "a" * 64))
            matrix.archive(arch_cand, single_probe_archive("2" * 40, "b" * 64))
            arch_out = io.StringIO()
            with redirect_stdout(arch_out):
                arch_report = matrix.main([
                    "regress", str(arch_rep),
                    "--baseline-raw", str(arch_base),
                    "--candidate-raw", str(arch_cand),
                    "--mode", "index",
                ])
            self.assertEqual(arch_report["decision"], "inconclusive")
            self.assertIn("LIMITATION:", arch_out.getvalue())

            # Sample-domain oracle rejects audio-corrupted candidate probe.
            with self.assertRaises(ValueError), redirect_stdout(io.StringIO()):
                matrix.collect_regression(
                    base_probe, cand_bad_audio, "1" * 40, "2" * 40, "ac", 6, mode="index",
                )

            # Legacy single-probe CLI remains backward-compatible.
            legacy_raw = d / "legacy.json"
            legacy_rep = d / "legacy_report.json"
            matrix.archive(legacy_raw, single_probe_archive("1" * 40, "a" * 64))
            with redirect_stdout(io.StringIO()):
                legacy = matrix.main([str(legacy_raw), str(legacy_rep)])
            self.assertEqual(legacy["decision"], "opt-in only")
            self.assertEqual(len(legacy["raw_sha256"]), 64)


if __name__ == "__main__":
    unittest.main()
