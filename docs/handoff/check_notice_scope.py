#!/usr/bin/env python3
"""RE-SCOPE-09 notice-scope delta checker.

Derives runtime-notice scope versus build-only scope from the locked Windows
dependency inventory, distinguishes missing runtime license rows from
build-only differences, and proves the distinction with one missing-runtime
and one build-only mutation fixture. Offline only.
"""
import argparse
import copy
import json
import sys
from hashlib import sha256
from pathlib import Path

INVENTORY = "docs/evidence/forge-6196e56-windows-inventory.json"
NON_RUNTIME_SCOPES = {"build", "compile", "root"}
EXPECTED_BUILD_ONLY = {
    "autocfg", "cc", "find-msvc-tools", "shlex",  # build scripts/host tools
    "proc-macro2", "quote", "rustversion", "serde_derive", "syn",
    "thiserror-impl", "tracing-attributes", "unicode-ident", "visibility",  # compile-time proc macro chain
    "forge-vst3",  # root package itself, not a distributed dependency
}


def sha256_bytes(data):
    return sha256(data).hexdigest()


def add(checks, code, ok, detail):
    checks.append({"code": code, "status": "passed" if ok else "failed", "detail": detail})
    return bool(ok)


def derive(inventory):
    """Partition inventory rows into runtime-notice and build-only scopes."""
    runtime = []
    build_only = []
    for pkg in inventory["packages"]:
        key = (pkg["name"], pkg["version"])
        if "runtime" in pkg.get("scopes", []):
            runtime.append(key)
        elif set(pkg.get("scopes", [])) <= NON_RUNTIME_SCOPES:
            build_only.append(key)
    return runtime, build_only


def notice_findings(inventory):
    """Runtime rows missing license expression metadata are missing runtime
    license rows. Build-only rows missing the same are build-only
    differences, never runtime-notice findings."""
    missing_runtime = []
    build_only_differences = []
    for pkg in inventory["packages"]:
        if pkg.get("license"):
            continue
        key = f"{pkg['name']} {pkg['version']}"
        if "runtime" in pkg.get("scopes", []):
            missing_runtime.append(key)
        else:
            build_only_differences.append(key)
    return missing_runtime, build_only_differences


def validate(inventory):
    checks = []
    context = {}
    ok = True

    scope_counts = inventory.get("scope_counts", {})
    counts_ok = (
        scope_counts.get("runtime") == 69
        and scope_counts.get("build") == 4
        and scope_counts.get("compile") == 10
        and scope_counts.get("root") == 1
        and inventory.get("package_count") == 84
    )
    ok &= add(checks, "notice-scope-inventory-shape", counts_ok,
              "locked Windows inventory carries 84 packages: 69 runtime, 4 build, 10 compile, 1 root"
              if counts_ok else f"unexpected inventory shape {scope_counts}/{inventory.get('package_count')}")

    runtime, build_only = derive(inventory)
    partition_ok = (
        len(runtime) == 69
        and len(build_only) == 15
        and not ({name for name, _ in runtime} & {name for name, _ in build_only})
    )
    context["runtime_row_count"] = len(runtime)
    context["build_only_rows"] = sorted(f"{n} {v}" for n, v in build_only)
    ok &= add(checks, "notice-scope-partition", partition_ok,
              "every row partitions exactly once: 69 runtime-notice rows, 15 build-only rows, zero overlap"
              if partition_ok else f"partition {len(runtime)}/{len(build_only)}")

    expected_ok = {name for name, _ in build_only} == EXPECTED_BUILD_ONLY
    context["build_only_delta"] = sorted({name for name, _ in build_only} ^ EXPECTED_BUILD_ONLY)
    ok &= add(checks, "notice-scope-build-only-delta", expected_ok,
              "build-only delta exactly matches the disposition candidates: 4 build-host rows, 10 compile/proc-macro rows, 1 root"
              if expected_ok else f"delta vs expected {context['build_only_delta']}")

    missing_runtime, build_only_diffs = notice_findings(inventory)
    clean_ok = not missing_runtime and not build_only_diffs
    context["missing_runtime_license_rows"] = missing_runtime
    context["build_only_license_differences"] = build_only_diffs
    ok &= add(checks, "notice-scope-current-clean", clean_ok,
              "current inventory has zero missing runtime license rows and zero build-only license differences"
              if clean_ok else f"missing runtime {missing_runtime}, build-only diffs {build_only_diffs}")

    # Mutation fixture 1: a runtime row loses license metadata — must be a
    # missing runtime license finding.
    mutated = copy.deepcopy(inventory)
    target = next(pkg for pkg in mutated["packages"] if "runtime" in pkg["scopes"])
    target["license"] = None
    miss, diffs = notice_findings(mutated)
    exact = miss == [f"{target['name']} {target['version']}"] and not diffs
    ok &= add(checks, "notice-scope-selftest-missing-runtime", exact,
              f"runtime row {target['name']} without license metadata is flagged as exactly one missing runtime license row"
              if exact else f"runtime mutation produced {miss}/{diffs}")

    # Mutation fixture 2: a build-only row loses license metadata — must NOT
    # be a runtime-notice finding; it is a build-only difference.
    mutated = copy.deepcopy(inventory)
    target = next(pkg for pkg in mutated["packages"] if pkg["name"] == "cc")
    target["license"] = None
    miss, diffs = notice_findings(mutated)
    exact = not miss and diffs == [f"cc {target['version']}"]
    ok &= add(checks, "notice-scope-selftest-build-only", exact,
              "build-only row cc without license metadata is a build-only difference, never a runtime-notice finding"
              if exact else f"build-only mutation produced {miss}/{diffs}")

    # Mutation fixture 3: a build-only row wrongly scoped runtime must surface
    # in the runtime partition (scope drift detection).
    mutated = copy.deepcopy(inventory)
    target = next(pkg for pkg in mutated["packages"] if pkg["name"] == "rustversion")
    target["scopes"] = ["compile", "runtime"]
    runtime2, build_only2 = derive(mutated)
    exact = len(runtime2) == 70 and ("rustversion", target["version"]) in runtime2
    ok &= add(checks, "notice-scope-selftest-scope-drift", exact,
              "build-only row rescoped into runtime is detected in the runtime partition"
              if exact else "scope drift not detected")
    return ok, checks, context


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", default=INVENTORY)
    parser.add_argument("--json")
    args = parser.parse_args()

    inventory = json.loads(Path(args.inventory).read_text())
    ok, checks, context = validate(inventory)
    passed = sum(1 for row in checks if row["status"] == "passed")
    for row in checks:
        print(f"{row['status'].upper()} {row['code']}: {row['detail']}")
    print(f"notice-scope: {passed} passed, {len(checks) - passed} failed")
    result = {
        "tool": "check_notice_scope",
        "schema_version": 1,
        "ok": ok,
        "passed_count": passed,
        "failed_count": len(checks) - passed,
        "inventory_sha256": sha256_bytes(Path(args.inventory).read_bytes()),
        "checks": checks,
        **context,
    }
    if args.json:
        Path(args.json).write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
