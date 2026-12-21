"""Validate isolated correction evidence packages for owner-scoped Windows work.

Python 3.10+. Profiles currently cover remembered-output/device recovery and
Help/F12 spacing. The checker validates exact git identity, substantive source
and test evidence, and complete physical witness rows. It does not execute
Windows GUI/audio tests and does not admit a correction into release scope.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys

HEX40 = re.compile(r"^[0-9a-f]{40}$")
PROFILES = {
    "device-recovery": {
        "rows": {
            "fresh_profile_boot_default": {"observed_output"},
            "remember_named_output_restart": {"observed_output"},
            "missing_remembered_output_restart_default_fallback": {"observed_output", "warning_visible"},
            "no_output_null_warning_retry": {"warning_visible", "retry_visible"},
            "unplug_during_playback_visible_loss": {"witness"},
            "replug_recovery_or_retry": {"witness"},
            "settings_retry_restores_without_restart": {"observed_output"},
            "explicit_null_project_transition_preserved": {"witness"},
            "unflushed_output_memory_project_transition": {"witness"},
            "settings_reflects_remembered_output": {"witness"},
            "retry_output_targets_remembered_device": {"observed_output"},
            "settings_missing_device_choice_visible": {"witness"},
            "settings_refresh_matches_stable_id_then_name": {"witness"},
            "failed_apply_preserves_memory": {"witness"},
            "explicit_apply_default_may_clear_memory": {"witness"},
            "pending_edits_non_destructive": {"witness"},
        },
        "effects": ("apply_persists_device_identity", "boot_remembered_default_null_order", "fallback_warning_retry", "no_audio_thread_io", "project_transition_preserves_audio_intent", "settings_retry_targets_memory", "settings_identity_selection_and_missing_visibility", "non_destructive_failures_and_pending_edits", "explicit_default_clear_semantics"),
    },
    "help-f12": {
        "rows": {
            "help_menu_scale_100_no_overlap": {"measured_gap_px"},
            "help_menu_scale_125_no_collision": {"measured_gap_px"},
            "help_menu_scale_150_no_overlap": {"measured_gap_px"},
            "keyboard_f12_opens_overlay": {"witness"},
            "keyboard_menu_activation": {"witness"},
            "mouse_menu_activation_regression": {"witness"},
        },
        "effects": ("shortcut_hint_spacing", "menu_activation_preserved", "diagnostics_overlay_preserved"),
    },
}


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def substantive(value):
    return isinstance(value, str) and bool(value.strip()) and "<" not in value


def git_stdout(repo, args):
    result = subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, timeout=10)
    return result.stdout.strip() if result.returncode == 0 else None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--profile", choices=sorted(PROFILES), required=True)
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    checks = []
    ok = True
    try:
        data = json.loads(args.evidence.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        data = {}
        load_error = str(exc)
    else:
        load_error = None
    ok &= add(checks, "evidence-json-readable", load_error is None,
              "evidence JSON is readable" if load_error is None else f"evidence JSON is unreadable: {load_error}")
    if not isinstance(data, dict):
        data = {}
    profile = PROFILES[args.profile]
    ok &= add(checks, "profile-match", data.get("profile") == args.profile,
              f"evidence declares profile {args.profile}")

    correction = data.get("correction") if isinstance(data.get("correction"), dict) else {}
    revision = correction.get("revision")
    tree = correction.get("tree")
    shape = isinstance(revision, str) and HEX40.fullmatch(revision) and isinstance(tree, str) and HEX40.fullmatch(tree)
    ok &= add(checks, "correction-identity-shape", bool(shape), "correction carries exact lowercase full commit and tree IDs")
    ok &= add(checks, "correction-evidence-reference", substantive(correction.get("evidence")),
              "correction evidence names a substantive integrator/QA reference")
    if shape:
        actual = git_stdout(args.repo_root, ["rev-parse", f"{revision}^{{tree}}"])
        ok &= add(checks, "correction-tree-matches-git", actual == tree,
                  "correction revision resolves in git to the declared tree")
    else:
        ok &= add(checks, "correction-tree-matches-git", False, "correction tree cannot be validated without exact identity")
    base_rev = correction.get("base_revision")
    base_tree = correction.get("base_tree")
    base_shape = isinstance(base_rev, str) and HEX40.fullmatch(base_rev) and isinstance(base_tree, str) and HEX40.fullmatch(base_tree)
    ok &= add(checks, "base-identity-shape", bool(base_shape), "evidence pins the exact isolated-work base commit/tree")
    if shape and base_shape:
        base_actual = git_stdout(args.repo_root, ["rev-parse", f"{base_rev}^{{tree}}"])
        ancestry = subprocess.run(["git", "merge-base", "--is-ancestor", base_rev, revision], cwd=args.repo_root,
                                  capture_output=True).returncode == 0
        delta = subprocess.run(["git", "diff", "--name-only", base_rev, revision], cwd=args.repo_root,
                               capture_output=True, text=True, timeout=10)
        ok &= add(checks, "base-retained", base_actual == base_tree and ancestry and revision != base_rev and bool(delta.stdout.strip()),
                  "declared base resolves to its tree, is retained as a correction ancestor, and the correction has a nonempty source delta")
    else:
        ok &= add(checks, "base-retained", False, "base cannot be validated without exact correction/base identities")

    effects = data.get("source_effects") if isinstance(data.get("source_effects"), dict) else {}
    missing_effects = [key for key in profile["effects"] if not substantive(effects.get(key))]
    ok &= add(checks, "source-effect-evidence", not missing_effects,
              "all declared source effects are substantively accounted for" if not missing_effects else "missing source-effect evidence: " + ", ".join(missing_effects))

    tests = data.get("tests")
    test_shape = isinstance(tests, list) and bool(tests)
    if test_shape:
        for row in tests:
            if (not isinstance(row, dict) or not substantive(row.get("name")) or row.get("status") != "passed"
                    or not substantive(row.get("evidence"))):
                test_shape = False
    ok &= add(checks, "test-evidence", bool(test_shape), "at least one named regression/unit test passed with substantive evidence")

    physical = data.get("physical_matrix") if isinstance(data.get("physical_matrix"), dict) else {}
    missing = sorted(set(profile["rows"]) - set(physical))
    row_shape = not missing
    incomplete = []
    for key, required_fields in profile["rows"].items():
        row = physical.get(key)
        if not isinstance(row, dict) or row.get("status") != "passed" or not substantive(row.get("evidence")):
            row_shape = False
            incomplete.append(key)
            continue
        for field in required_fields:
            value = row.get(field)
            if field == "measured_gap_px":
                if not isinstance(value, (int, float)) or value <= 0:
                    row_shape = False
                    incomplete.append(f"{key}.{field}")
            elif field == "warning_visible" or field == "retry_visible":
                if value is not True:
                    row_shape = False
                    incomplete.append(f"{key}.{field}")
            elif not substantive(value):
                row_shape = False
                incomplete.append(f"{key}.{field}")
    detail = "all required physical witness rows pass with substantive evidence and typed measurements"
    if missing:
        detail = "missing physical rows: " + ", ".join(missing)
    elif incomplete:
        detail = "incomplete physical rows/fields: " + ", ".join(incomplete)
    ok &= add(checks, "physical-matrix-complete", row_shape, detail)

    report = {
        "schema_version": 1,
        "tool": "check_isolated_correction_evidence",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "profile": args.profile,
        "checks": checks,
        "passed_count": sum(1 for row in checks if row["status"] == "passed"),
        "failed_count": sum(1 for row in checks if row["status"] == "failed"),
        "ok": ok,
    }
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for row in checks:
        print(("PASS" if row["status"] == "passed" else "FAIL") + f" {row['code']}: {row['detail']}")
    print(f"{'ok' if ok else 'failed'}: {report['passed_count']} passed, {report['failed_count']} failed")
    print("NOTE: isolated owner-scope evidence only; no release inclusion or publication authorization")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
