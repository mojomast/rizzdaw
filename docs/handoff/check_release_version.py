"""Check release version consistency for source and packaged RizzDAW binaries.

Python 3.10+. This is a release-engineering verification helper; it does not
edit the integrator-owned workspace metadata it inspects.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys


VERSION_LITERAL = re.compile(r'^version\s*=\s*"([^"]+)"')
CLI_VERSION = re.compile(r"^rizzdaw-cli\s+(\S+)\s*$")


def manifest_version(path, workspace_version):
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        return None, f"cannot read manifest: {exc}"
    in_package = False
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("["):
            in_package = stripped == "[package]"
            continue
        if not in_package:
            continue
        if stripped == "version.workspace = true":
            return workspace_version, "inherited from workspace.package"
        match = VERSION_LITERAL.match(stripped)
        if match:
            return match.group(1), "explicit package version"
    return None, "missing [package] version"


def package_name(path):
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    in_package = False
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("["):
            in_package = stripped == "[package]"
            continue
        if in_package and stripped.startswith("name"):
            match = re.match(r'^name\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    return None


def workspace_version(root):
    path = root / "Cargo.toml"
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise ValueError(f"cannot read workspace Cargo.toml: {exc}")
    in_workspace_package = False
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("["):
            in_workspace_package = stripped == "[workspace.package]"
            continue
        if in_workspace_package:
            match = VERSION_LITERAL.match(stripped)
            if match:
                return match.group(1)
    raise ValueError("workspace Cargo.toml has no [workspace.package] version")


def add(checks, name, status, expected, actual, detail):
    checks.append({
        "name": name,
        "status": status,
        "expected": expected,
        "actual": actual,
        "detail": detail,
    })


def check_cli(path, expected, checks):
    if not path.is_file():
        add(checks, "cli-binary-version", "failed", expected, None,
            f"CLI binary not found: {path}")
        return
    try:
        result = subprocess.run([str(path.resolve()), "--version"], text=True,
                                capture_output=True, timeout=15)
    except (OSError, subprocess.TimeoutExpired) as exc:
        add(checks, "cli-binary-version", "failed", expected, None,
            f"CLI --version could not execute: {exc}")
        return
    output = result.stdout.strip().splitlines()
    first = output[0].strip() if output else ""
    match = CLI_VERSION.match(first)
    if result.returncode != 0 or not match:
        add(checks, "cli-binary-version", "failed", expected, first or None,
            f"unexpected --version result; exit {result.returncode}, stderr: {result.stderr.strip()[:200]}")
        return
    actual = match.group(1)
    add(checks, "cli-binary-version", "passed" if actual == expected else "failed",
        expected, actual, "executed CLI --version")


def build_report(root, expected, cli=None, package_root=None, package_manifests=()):
    checks = []
    try:
        workspace = workspace_version(root)
        add(checks, "workspace-version", "passed" if workspace == expected else "failed",
            expected, workspace, "Cargo.toml [workspace.package] version")
    except ValueError as exc:
        workspace = None
        add(checks, "workspace-version", "failed", expected, None, str(exc))

    for name, manifest in (
        ("desktop-manifest-version", root / "apps/rizzdaw/Cargo.toml"),
        ("cli-manifest-version", root / "apps/rizzdaw-cli/Cargo.toml"),
    ):
        actual, detail = manifest_version(manifest, workspace)
        add(checks, name,
            "passed" if actual == expected else "failed", expected, actual, detail)

    for manifest in package_manifests or ():
        actual, detail = manifest_version(manifest, workspace)
        name = package_name(manifest) or manifest.stem
        add(checks, f"package-manifest-version:{name}",
            "passed" if actual == expected else "failed", expected, actual,
            f"{detail} at {manifest}")

    cli_path = cli
    if cli_path is None and package_root is not None:
        for name in ("rizzdaw-cli.exe", "rizzdaw-cli"):
            candidate = package_root / name
            if candidate.is_file():
                cli_path = candidate
                break
    if cli_path is not None:
        check_cli(cli_path, expected, checks)
    elif package_root is not None:
        add(checks, "cli-binary-version", "failed", expected, None,
            f"no rizzdaw-cli executable found in package root: {package_root}")
    else:
        add(checks, "cli-binary-version", "skipped", expected, None,
            "no CLI binary or package root supplied")

    failed = sum(item["status"] == "failed" for item in checks)
    return {
        "schema_version": 1,
        "tool": "check_release_version",
        "generated_utc": datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z"),
        "expected_version": expected,
        "source_root": str(root),
        "checks": checks,
        "ok": failed == 0,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("expected", help="expected release version, for example 0.9.1")
    parser.add_argument("--root", type=Path, default=Path.cwd(), help="source checkout root")
    parser.add_argument("--cli", type=Path, help="built rizzdaw-cli executable to query")
    parser.add_argument("--package-root", type=Path, help="extracted release package root")
    parser.add_argument("--package-manifest", action="append", dest="package_manifests", type=Path,
                        help="additional independent package Cargo.toml to check; repeatable")
    parser.add_argument("--json", type=Path, help="write machine-readable report")
    args = parser.parse_args()

    package_manifests = [
        manifest if manifest.is_absolute() else args.root / manifest
        for manifest in args.package_manifests or ()
    ]
    try:
        report = build_report(args.root, args.expected, args.cli, args.package_root, package_manifests)
    except ValueError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    payload = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(payload, encoding="utf-8")
    for check in report["checks"]:
        print(f"{check['status'].upper()}: {check['name']}: expected {check['expected']}, "
              f"actual {check['actual']} ({check['detail']})", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
