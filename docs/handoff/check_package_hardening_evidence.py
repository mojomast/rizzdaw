"""Validate package-only hardening evidence for a RizzDAW release artifact.

This checker binds producer/QA evidence to actual local artifact bytes. It
validates COFF timestamp normalization, deterministic rebuild accounting, MSI
artifact identity/shape, copied changelog evidence and preflight provenance.
It does not execute installers or rebuild the product.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import struct

HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
EXE_NAMES = ("studio.exe", "rizzdaw.exe", "rizzdaw-cli.exe")


def add(checks, code, passed, detail):
    checks.append({"code": code, "status": "passed" if passed else "failed", "detail": detail})
    return bool(passed)


def substantive(value):
    return isinstance(value, str) and bool(value.strip()) and "<" not in value


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def pe_timestamp(path):
    data = path.read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE image")
    return struct.unpack_from("<I", data, pe + 8)[0]


def artifact_row(value):
    return (isinstance(value, dict) and isinstance(value.get("bytes"), int) and value["bytes"] > 0
            and isinstance(value.get("sha256"), str) and HEX64.fullmatch(value["sha256"] or ""))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--expected-source-revision", required=True)
    parser.add_argument("--expected-source-tree", required=True)
    parser.add_argument("--package-root", type=Path, required=True)
    parser.add_argument("--msi", type=Path, required=True)
    parser.add_argument("--expected-msi-sha256")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    checks = []
    ok = True
    try:
        data = json.loads(args.evidence.read_text(encoding="utf-8"))
        load_error = None
    except (OSError, json.JSONDecodeError) as exc:
        data = {}
        load_error = str(exc)
    ok &= add(checks, "evidence-json-readable", load_error is None,
              "evidence JSON is readable" if load_error is None else f"evidence JSON unreadable: {load_error}")
    if not isinstance(data, dict):
        data = {}
    revision = str(data.get("source_revision", "")).lower()
    tree = str(data.get("source_tree", "")).lower()
    expected_revision = args.expected_source_revision.lower()
    expected_tree = args.expected_source_tree.lower()
    ok &= add(checks, "exact-runtime-source-pins", revision == expected_revision and tree == expected_tree
              and HEX40.fullmatch(revision or "") and HEX40.fullmatch(tree or ""),
              "evidence pins the exact expected runtime source commit/tree")
    scope = data.get("scope") if isinstance(data.get("scope"), dict) else {}
    ok &= add(checks, "package-only-scope", scope.get("package_only") is True and scope.get("no_runtime_source_delta") is True
              and scope.get("no_new_rehearsal_claimed") is True and substantive(scope.get("provenance")),
              "evidence declares package-only scope, no runtime source delta and substantive provenance")

    pe = data.get("pe_normalization") if isinstance(data.get("pe_normalization"), dict) else {}
    expected_ts = pe.get("normalized_timestamp")
    pe_rows = pe.get("executables")
    shape = isinstance(expected_ts, int) and isinstance(pe_rows, dict) and all(name in pe_rows for name in EXE_NAMES)
    local_bad = []
    evidence_bad = []
    if shape:
        for name in EXE_NAMES:
            row = pe_rows.get(name)
            if not artifact_row(row) or row.get("pe_timestamp") != expected_ts:
                evidence_bad.append(name)
            path = args.package_root / name
            if not path.is_file():
                local_bad.append(name + ":missing")
                continue
            try:
                actual_ts = pe_timestamp(path)
            except (OSError, ValueError, struct.error) as exc:
                local_bad.append(name + ":" + str(exc))
                continue
            actual = {"bytes": path.stat().st_size, "sha256": sha256_file(path)}
            if actual_ts != expected_ts or not artifact_row(row) or actual["bytes"] != row.get("bytes") or actual["sha256"] != row.get("sha256"):
                local_bad.append(name)
    ok &= add(checks, "pe-normalization-evidence-shape", bool(shape) and not evidence_bad,
              "all three executables have artifact identities and the declared normalized COFF timestamp" if shape and not evidence_bad else
              "missing/mismatched PE evidence rows: " + (", ".join(evidence_bad) if evidence_bad else "incomplete shape"))
    ok &= add(checks, "pe-normalization-local-binding", bool(shape) and not local_bad,
              "local packaged executables exactly match evidence and normalized COFF timestamps" if shape and not local_bad else
              "local executable mismatch: " + (", ".join(local_bad) if local_bad else "incomplete evidence shape"))

    rebuild = data.get("deterministic_rebuild") if isinstance(data.get("deterministic_rebuild"), dict) else {}
    runs = rebuild.get("runs")
    run_shape = isinstance(runs, list) and len(runs) >= 2
    mismatch = []
    baseline = {}
    if run_shape:
        for index, run in enumerate(runs):
            if not isinstance(run, dict) or run.get("clean_checkout") is not True or not substantive(run.get("builder")) or not substantive(run.get("command")) or run.get("exit_code") != 0:
                run_shape = False
                mismatch.append(f"run{index}-metadata")
                continue
            outputs = run.get("outputs")
            if not isinstance(outputs, dict):
                run_shape = False
                mismatch.append(f"run{index}-outputs")
                continue
            for name in EXE_NAMES:
                row = outputs.get(name)
                if not artifact_row(row):
                    run_shape = False
                    mismatch.append(f"run{index}-{name}")
                    continue
                key = (row["bytes"], row["sha256"])
                baseline.setdefault(name, key)
                if baseline[name] != key:
                    mismatch.append(name)
        if run_shape:
            final_rows = rebuild.get("final_matches_rebuild")
            if final_rows is not True:
                mismatch.append("final-match-declaration")
            for name in EXE_NAMES:
                path = args.package_root / name
                if path.is_file() and baseline.get(name) and (path.stat().st_size, sha256_file(path)) != baseline[name]:
                    mismatch.append(name + "-local")
    ok &= add(checks, "deterministic-rebuild-evidence", bool(run_shape) and not mismatch,
              "at least two clean rebuilds produce identical executable bytes and match the packaged executables" if run_shape and not mismatch else
              "deterministic rebuild gaps: " + (", ".join(sorted(set(mismatch))) if mismatch else "fewer than two valid runs"))

    msi_ev = data.get("msi") if isinstance(data.get("msi"), dict) else {}
    msi_shape = artifact_row(msi_ev) and msi_ev.get("ole_magic_validated") is True and substantive(msi_ev.get("name")) and substantive(msi_ev.get("metadata_evidence"))
    msi_bad = []
    if args.msi.is_file():
        actual_msi = {"bytes": args.msi.stat().st_size, "sha256": sha256_file(args.msi)}
        magic = args.msi.read_bytes()[:8] == bytes.fromhex("d0cf11e0a1b11ae1")
        if not magic:
            msi_bad.append("not-OLE-compound-file")
        if msi_shape and (actual_msi["bytes"] != msi_ev["bytes"] or actual_msi["sha256"] != msi_ev["sha256"]):
            msi_bad.append("evidence-identity-mismatch")
        if args.expected_msi_sha256 and actual_msi["sha256"] != args.expected_msi_sha256.lower():
            msi_bad.append("expected-sha256-mismatch")
    else:
        msi_bad.append("missing-file")
    ok &= add(checks, "msi-evidence-shape", bool(msi_shape),
              "MSI evidence carries byte/hash identity and substantive metadata evidence")
    ok &= add(checks, "msi-local-binding", not msi_bad,
              "local MSI exists, has OLE compound-file magic and exactly matches evidence/expected hash" if not msi_bad else
              "MSI local mismatch: " + ", ".join(msi_bad))

    changelog = data.get("changelog") if isinstance(data.get("changelog"), dict) else {}
    clauses = changelog.get("required_clauses") if isinstance(changelog.get("required_clauses"), dict) else {}
    required_clauses = ("display_requirement", "first_run_welcome_vs_night_market", "inherited_second_f12", "upgrade_rollback_limits", "mpl_source_availability")
    clause_missing = [name for name in required_clauses if clauses.get(name) is not True]
    root = args.package_root.resolve()
    raw_changelog_path = str(changelog.get("path", ""))
    unsafe_changelog = not raw_changelog_path or Path(raw_changelog_path).is_absolute() or ".." in Path(raw_changelog_path).parts
    changelog_path = (root / raw_changelog_path).resolve()
    ch_bad = list(clause_missing)
    if not unsafe_changelog and changelog_path.is_file() and changelog_path.parent == root:
        raw = changelog_path.read_bytes()
        text = raw.decode("utf-8", errors="replace")
        actual_hash = hashlib.sha256(raw).hexdigest()
        lowered = text.lower()
        content_failures = []
        if changelog.get("sha256") != actual_hash:
            content_failures.append("hash")
        if "DRAFT" in text or "0.9.1" not in text:
            content_failures.append("version-or-draft-marker")
        if "Recommended minimum display resolution: **1920×1080** for standalone RizzDAW." not in text:
            content_failures.append("display-requirement-wording")
        if "welcome" not in lowered or "night market" not in lowered:
            content_failures.append("welcome-night-market-wording")
        if "second-f12" not in lowered or "inherited" not in lowered:
            content_failures.append("second-f12-wording")
        if "upgrade/rollback" not in lowered or "does not cover" not in lowered:
            content_failures.append("upgrade-rollback-limits")
        if "mpl" not in lowered or "source" not in lowered or "availability" not in lowered:
            content_failures.append("mpl-source-availability")
        if content_failures:
            ch_bad.append("local-content-or-hash-mismatch:" + ",".join(content_failures))
    else:
        ch_bad.append("missing-root-file")
    ok &= add(checks, "changelog-copy-evidence", not ch_bad,
              "root changelog exactly matches evidence and carries all required release-note clauses" if not ch_bad else
              "changelog gaps: " + ", ".join(ch_bad))

    preflight = data.get("preflight") if isinstance(data.get("preflight"), dict) else {}
    pre_ok = (preflight.get("exit_code") == 0 and preflight.get("clean_source") is True and preflight.get("exact_source") is True
              and preflight.get("package_inputs_present") is True and preflight.get("fresh_outputs") is True
              and substantive(preflight.get("command")) and substantive(preflight.get("evidence")))
    ok &= add(checks, "preflight-validation-evidence", pre_ok,
              "producer preflight evidence records exact clean source, required inputs, fresh outputs and exit 0")

    report = {
        "schema_version": 1,
        "tool": "check_package_hardening_evidence",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "checks": checks,
        "passed_count": sum(row["status"] == "passed" for row in checks),
        "failed_count": sum(row["status"] == "failed" for row in checks),
        "ok": ok,
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(rendered, encoding="utf-8")
    print(rendered, end="")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
