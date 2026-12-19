"""Validate the generated package provenance README in an extracted release.

Python 3.10+. This checker validates READ-ME-FIRST.md against exact source
provenance and the reproducible packaging arrangement introduced for 0.9.1.
It does not prove the source checkout or artifact identity by itself; run it
through verify_release_candidate.py with exact revision/tree/date metadata.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import sys

TOOL = "check_package_readme"
SCHEMA_VERSION = 1
HEX40 = re.compile(r"^[0-9a-f]{40}$")
PLACEHOLDER = re.compile(r"@[A-Z]+@")


def sha256_file(path):
    import hashlib

    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def check(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="extracted package root")
    parser.add_argument("--source-revision", required=True, help="exact 40-hex packaged source commit")
    parser.add_argument("--source-tree", required=True, help="exact 40-hex packaged source tree")
    parser.add_argument("--commit-date", required=True, help="exact `git show -s --format=%%cI` commit date")
    parser.add_argument("--variant", required=True, help="packaging -Variant value")
    parser.add_argument("--json", type=Path, help="write machine-readable result")
    args = parser.parse_args()

    errors = []
    if not args.root.exists() or not args.root.is_dir():
        errors.append("extracted package root must be an existing directory")
    if not HEX40.fullmatch(args.source_revision):
        errors.append("--source-revision must be exactly 40 lowercase hex characters")
    if not HEX40.fullmatch(args.source_tree):
        errors.append("--source-tree must be exactly 40 lowercase hex characters")
    if not args.commit_date.strip():
        errors.append("--commit-date must be nonempty")
    if not args.variant.strip() or args.variant != args.variant.strip() or any(c in args.variant for c in "\r\n`"):
        errors.append("--variant must be a single trimmed line without backticks")
    if errors:
        for error in errors:
            print(f"ERROR: {error}", file=sys.stderr)
        return 2

    readme = args.root / "READ-ME-FIRST.md"
    checks = []
    ok = True
    text = None
    raw = b""
    exists = readme.exists() and readme.is_file()
    ok &= check(checks, "readme-regular-file", exists, "READ-ME-FIRST.md is a regular file" if exists else "READ-ME-FIRST.md is missing or not a regular file")
    if exists:
        try:
            raw = readme.read_bytes()
            text = raw.decode("utf-8")
            nonempty = bool(text.strip())
            ok &= check(checks, "readme-utf8-nonempty", nonempty, "README is nonempty UTF-8" if nonempty else "README is empty")
        except (OSError, UnicodeDecodeError) as exc:
            ok &= check(checks, "readme-utf8-nonempty", False, f"README is not readable UTF-8: {exc}")
            text = None
    if text is not None:
        placeholders = sorted(set(PLACEHOLDER.findall(text)))
        ok &= check(checks, "no-unrendered-placeholders", not placeholders, "no @TOKEN@ placeholders remain" if not placeholders else "unrendered placeholders: " + ", ".join(placeholders))
        revision_line = f"- Source revision: `{args.source_revision}`"
        ok &= check(checks, "exact-source-revision", revision_line in text.splitlines(), "source revision line exactly matches packaged revision")
        tree_line = f"- Tree: `{args.source_tree}`"
        ok &= check(checks, "exact-source-tree", tree_line in text.splitlines(), "source tree line exactly matches packaged tree")
        date_match = re.search(r"(?m)^- Built from commit dated: `([^`]+)`", text)
        date_ok = bool(date_match and date_match.group(1) == args.commit_date)
        detail = "commit date exactly matches packaged commit" if date_ok else f"commit date mismatch: found {date_match.group(1) if date_match else 'none'!r}, expected {args.commit_date!r}"
        ok &= check(checks, "exact-commit-date", date_ok, detail)
        variant_line = f"- Variant: {args.variant}"
        ok &= check(checks, "exact-variant", variant_line in text.splitlines(), "variant line exactly matches packaging variant")
        checkout_branch = bool(re.search(r"(?m)^- Source revision:.*\bbranch\b", text, re.IGNORECASE))
        ok &= check(checks, "no-checkout-local-branch", not checkout_branch, "source revision line omits checkout-local branch provenance")
        arrangement = "scripts/package-readme.md" in text and "No manual post-package edits" in text
        ok &= check(checks, "reproducible-arrangement-claim", arrangement, "README declares generation from scripts/package-readme.md with no manual post-package edits")
        crlf = b"\r\n" in raw
        ok &= check(checks, "lf-line-endings", not crlf, "README uses LF line endings enforced by .gitattributes")
        if args.variant == "evaluation":
            private_eval = "private evaluation candidate" in text and "Not a public release" in text
            ok &= check(checks, "evaluation-distribution-language", private_eval, "evaluation variant is explicitly private and not a public release")

    report = {
        "schema_version": SCHEMA_VERSION,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "root": str(args.root),
        "readme": str(readme),
        "source_revision": args.source_revision,
        "source_tree": args.source_tree,
        "commit_date": args.commit_date,
        "variant": args.variant,
        "checks": checks,
        "passed_count": sum(1 for item in checks if item["status"] == "passed"),
        "failed_count": sum(1 for item in checks if item["status"] == "failed"),
        "ok": ok,
    }
    if exists:
        report["readme_bytes"] = len(raw)
        report["readme_sha256"] = sha256_file(readme)
    if args.json:
        if args.json.exists() and args.json.resolve() == readme.resolve():
            print("ERROR: --json must not overwrite READ-ME-FIRST.md", file=sys.stderr)
            return 2
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for item in checks:
        print(("PASS" if item["status"] == "passed" else "FAIL") + f" {item['code']}: {item['detail']}")
    print(f"{'ok' if ok else 'failed'}: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
