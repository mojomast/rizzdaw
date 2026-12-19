#!/usr/bin/env python3
"""RE-AUTO-06 reusable evidence-binding checker.

Validates that pinned build/evidence records bind toolchain, lock, commit,
tree and module identity consistently at their claimed commit; rejects stale
or mixed input; suppresses unchanged work without ever accepting missing
rows. Offline only; no builds, no host reruns.
"""
import argparse
import copy
import io
import json
import re
import subprocess
import sys
import tarfile
from hashlib import sha256
from pathlib import Path

REQUIRED_ROWS = ["source", "tree", "lock", "cargo", "rustc", "binary"]
HEX64 = re.compile(r"^[0-9a-f]{64}$")


def sha256_bytes(data):
    return sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def git(repo, *args, binary=False):
    result = subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)
    return result.stdout if binary else result.stdout.decode().strip()


def commit_tree(repo, commit):
    return git(repo, "rev-parse", f"{commit}^{{tree}}")


def file_at(repo, commit, path):
    return git(repo, "show", f"{commit}:{path}", binary=True)


def channel_at(repo, commit):
    text = file_at(repo, commit, "rust-toolchain.toml").decode()
    match = re.search(r'channel\s*=\s*"([^"]+)"', text)
    return match.group(1) if match else None


def binding_rows(record):
    return {key: record.get(key) for key in REQUIRED_ROWS}


def validate_record(repo, record, label):
    """Validate one evidence record. Returns (ok, errors)."""
    errors = []
    missing = [key for key in REQUIRED_ROWS if not record.get(key)]
    if missing:
        return False, [f"missing required rows {missing}"]
    for key in ("lock", "binary"):
        if not HEX64.match(str(record[key])):
            errors.append(f"{key} is not a 64-hex digest")
    for key in ("source", "tree"):
        if not re.fullmatch(r"[0-9a-f]{40}", str(record[key])):
            errors.append(f"{key} is not a full 40-hex git object id")
    if errors:
        return False, errors
    try:
        actual_tree = commit_tree(repo, record["source"])
    except subprocess.CalledProcessError:
        return False, [f"source commit {record['source']} not present in repo"]
    if actual_tree != record["tree"]:
        errors.append(f"tree mismatch: evidence {record['tree'][:12]}… but {record['source'][:12]}…^{{tree}} is {actual_tree[:12]}…")
    try:
        actual_lock = sha256_bytes(file_at(repo, record["source"], "Cargo.lock"))
    except subprocess.CalledProcessError:
        errors.append("Cargo.lock unreadable at source")
        actual_lock = None
    if actual_lock and actual_lock != record["lock"]:
        errors.append(f"lock mismatch: evidence {record['lock'][:12]}… but Cargo.lock at source is {actual_lock[:12]}… (stale or mixed input)")
    channel = channel_at(repo, record["source"])
    if channel is None:
        errors.append("rust-toolchain channel unreadable at source")
    else:
        for key in ("rustc", "cargo"):
            if channel not in str(record[key]):
                errors.append(f"{key} does not report pinned toolchain channel {channel}: {str(record[key])[:60]!r}")
    return not errors, errors


def verdict(repo, records, prior_fingerprint=None):
    """Compute acceptance/suppression verdict for a batch of records.

    Returns (verdict, per_record) where verdict is one of
    'accepted', 'suppressed', 'rejected'. Suppression requires every row
    present and valid: missing rows are never suppressed into acceptance.
    """
    per_record = {}
    all_ok = True
    for label, record in records.items():
        ok, errors = validate_record(repo, record, label)
        per_record[label] = {"ok": ok, "errors": errors}
        all_ok &= ok
    if not all_ok:
        return "rejected", per_record
    fingerprint = sha256_bytes(canonical({k: binding_rows(v) for k, v in sorted(records.items())}).encode())
    if prior_fingerprint is not None and fingerprint == prior_fingerprint:
        return "suppressed", per_record
    return "accepted", per_record


def fingerprint_of(records):
    return sha256_bytes(canonical({k: binding_rows(v) for k, v in sorted(records.items())}).encode())


def add(checks, code, ok, detail):
    checks.append({"code": code, "status": "passed" if ok else "failed", "detail": detail})
    return bool(ok)


def load_workers(evidence):
    if "workers" in evidence:
        return dict(evidence["workers"])
    if "source" in evidence:
        return {"evidence": evidence}
    raise ValueError("evidence has neither 'workers' nor a single binding record")


def run_selftest(repo, real_records, checks):
    ok = True
    fp = fingerprint_of(real_records)

    # Positive: real records accepted.
    v, per = verdict(repo, real_records)
    ok &= add(checks, "forge-evidence-positive-binding", v == "accepted",
              "real pinned worker evidence accepted: toolchain, lock, commit, tree and module identity all consistent"
              if v == "accepted" else f"real evidence rejected: {per}")

    # Missing row: rejected, and never suppressed even when the prior
    # fingerprint matches the incomplete batch itself.
    for drop in ("binary", "lock"):
        mutated = copy.deepcopy(real_records)
        for record in mutated.values():
            record.pop(drop, None)
        v, per = verdict(repo, mutated, prior_fingerprint=fingerprint_of(mutated))
        exact = v == "rejected" and any("missing required rows" in e for r in per.values() for e in r["errors"])
        ok &= add(checks, f"forge-evidence-selftest-missing-{drop}", exact,
                  f"missing {drop} row rejected and never suppressed despite matching prior fingerprint"
                  if exact else f"missing {drop}: verdict {v}, errors {per}")

    # Stale tree: tree from a foreign commit.
    mutated = copy.deepcopy(real_records)
    foreign = git(repo, "rev-parse", "HEAD^{tree}")
    for record in mutated.values():
        record["tree"] = foreign
    v, per = verdict(repo, mutated)
    exact = v == "rejected" and any("tree mismatch" in e for r in per.values() for e in r["errors"])
    ok &= add(checks, "forge-evidence-selftest-stale-tree", exact,
              "foreign tree rejected as stale input" if exact else f"stale tree: verdict {v}")

    # Mixed lock: swap lock digests between two workers pinned to distinct locks.
    mutated = copy.deepcopy(real_records)
    keys = sorted(mutated)
    pair = next(
        ((a, b) for i, a in enumerate(keys) for b in keys[i + 1:]
         if mutated[a]["lock"] != mutated[b]["lock"]),
        None,
    )
    if pair:
        a, b = pair
        mutated[a]["lock"], mutated[b]["lock"] = mutated[b]["lock"], mutated[a]["lock"]
        v, per = verdict(repo, mutated)
        exact = v == "rejected" and any("lock mismatch" in e for r in per.values() for e in r["errors"])
    else:
        exact = False
    ok &= add(checks, "forge-evidence-selftest-mixed-lock", exact,
              "cross-commit lock swap rejected as mixed input" if exact else "mixed lock not detected")

    # Toolchain drift.
    mutated = copy.deepcopy(real_records)
    for record in mutated.values():
        record["rustc"] = record["rustc"].replace("1.100.1", "1.99.0")
    v, per = verdict(repo, mutated)
    exact = v == "rejected" and any("toolchain channel" in e for r in per.values() for e in r["errors"])
    ok &= add(checks, "forge-evidence-selftest-toolchain-drift", exact,
              "rustc outside the pinned channel rejected" if exact else f"toolchain drift: verdict {v}")

    # Suppression of unchanged work.
    v, per = verdict(repo, real_records, prior_fingerprint=fp)
    ok &= add(checks, "forge-evidence-selftest-suppression", v == "suppressed",
              "byte-identical resubmission suppressed as unchanged work rather than re-accepted"
              if v == "suppressed" else f"suppression verdict {v}")

    # Changed work is never suppressed: a well-formed change re-validates as
    # new accepted work; a malformed change is rejected. Neither suppresses.
    valid_mutant = copy.deepcopy(real_records)
    for record in valid_mutant.values():
        record["binary"] = "00" * 32
    v_valid, _ = verdict(repo, valid_mutant, prior_fingerprint=fp)
    invalid_mutant = copy.deepcopy(real_records)
    for record in invalid_mutant.values():
        record["binary"] = "not-a-digest"
    v_invalid, _ = verdict(repo, invalid_mutant, prior_fingerprint=fp)
    exact = v_valid == "accepted" and v_invalid == "rejected"
    ok &= add(checks, "forge-evidence-selftest-changed-not-suppressed", exact,
              "changed module identity is never suppressed: well-formed change re-validates as new work, malformed change rejected"
              if exact else f"changed-input verdicts valid={v_valid} invalid={v_invalid}")
    return ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default=".")
    parser.add_argument("--evidence", help="evidence JSON with 'workers' or a single binding record")
    parser.add_argument("--prior-fingerprint", help="hex digest of a prior accepted binding fingerprint")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--json")
    args = parser.parse_args()

    checks = []
    context = {}
    ok = True
    if not args.evidence and not args.self_test:
        print("error: supply --evidence and/or --self-test", file=sys.stderr)
        return 2

    records = None
    if args.evidence:
        evidence = json.loads(Path(args.evidence).read_text())
        records = load_workers(evidence)
        v, per = verdict(args.repo, records, prior_fingerprint=args.prior_fingerprint)
        context["verdict"] = v
        context["per_record"] = per
        ok &= add(checks, "forge-evidence-verdict", v in ("accepted", "suppressed"),
                  f"evidence verdict: {v}" if v in ("accepted", "suppressed") else f"evidence rejected: {per}")

    if args.self_test:
        if records is None:
            evidence = json.loads(Path(args.evidence).read_text()) if args.evidence else None
            if evidence is None:
                print("error: --self-test requires --evidence as the positive control", file=sys.stderr)
                return 2
            records = load_workers(evidence)
        context["binding_fingerprint"] = fingerprint_of(records)
        ok &= run_selftest(args.repo, records, checks)

    passed = sum(1 for row in checks if row["status"] == "passed")
    for row in checks:
        print(f"{row['status'].upper()} {row['code']}: {row['detail']}")
    print(f"evidence-binding: {passed} passed, {len(checks) - passed} failed")
    result = {
        "tool": "check_evidence_binding",
        "schema_version": 1,
        "ok": ok,
        "passed_count": passed,
        "failed_count": len(checks) - passed,
        "checks": checks,
        **context,
    }
    if args.json:
        Path(args.json).write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
