"""Validate Forge Option A program-automation withdrawal compatibility evidence.

Python 3.10+. Option A is the owner-directed interim contract subject to
compatibility review: withdraw kCanAutomate from the factory-program
parameter while preserving program selection/state, continuous parameter
IDs/automation, saved-state compatibility and honest migration limits. This
checker validates exact source shape plus evidence rows; it does not imply
publication approval or supersede long-term Option B design work.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys

HEX40 = re.compile(r"^[0-9a-f]{40}$")
EXPECTED_PARAM_IDS = {
    "ID_FILTER1_CUTOFF": "0x4647_0001",
    "ID_FILTER2_CUTOFF": "0x4647_0002",
    "ID_OSC1_POS": "0x4647_0003",
    "ID_OSC2_POS": "0x4647_0004",
    "ID_OSC1_LEVEL": "0x4647_0005",
    "ID_OSC2_LEVEL": "0x4647_0006",
    "ID_GLIDE_TIME": "0x4647_0007",
    "ID_WHEEL": "0x4647_0101",
    "ID_PRESSURE": "0x4647_0102",
    "ID_BEND": "0x4647_0103",
    "ID_SUSTAIN": "0x4647_0104",
    "ID_ALL_NOTES_OFF": "0x4647_0105",
    "ID_PANIC": "0x4647_0106",
    "ID_PROGRAM_CHANGE": "0x4647_0107",
}
REQUIRED_ROWS = {
    "program_parameter_info_nonautomatable",
    "continuous_parameter_ids_and_flags_preserved",
    "factory_program_selection_recall",
    "saved_state_program_value_compatible",
    "continuous_automation_envelope_preserved",
    "legacy_program_lane_inventory",
    "migration_limitation_documented",
}
REQUIRED_EFFECTS = (
    "program_automation_withdrawn",
    "program_selection_state_preserved",
    "continuous_ids_automation_preserved",
    "saved_state_compatibility",
    "migration_inventory",
)


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def substantive(value):
    return isinstance(value, str) and bool(value.strip()) and "<" not in value


def git_stdout(repo, args, text=True):
    result = subprocess.run(["git", *args], cwd=repo, capture_output=True, text=text, timeout=10)
    return result.stdout.strip() if result.returncode == 0 else None


def git_file(repo, revision, path):
    result = subprocess.run(["git", "show", f"{revision}:{path}"], cwd=repo,
                            capture_output=True, text=True, timeout=10)
    return result.stdout if result.returncode == 0 else None


def region(source, start_marker, end_marker):
    start = source.find(start_marker)
    if start < 0:
        return ""
    end = source.find(end_marker, start)
    return source[start:end if end >= 0 else len(source)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument("--base-revision", default="46686f7f541402cce917b78e6fd0a8ad586745d8")
    parser.add_argument("--base-tree", default="26e933dea3a41b9145b50706a5adffb0df9aae94")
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
              "Option A evidence JSON is readable" if load_error is None else f"evidence JSON is unreadable: {load_error}")
    if not isinstance(data, dict):
        data = {}
    correction = data.get("correction") if isinstance(data.get("correction"), dict) else {}
    revision = correction.get("revision")
    tree = correction.get("tree")
    shape = isinstance(revision, str) and HEX40.fullmatch(revision) and isinstance(tree, str) and HEX40.fullmatch(tree)
    ok &= add(checks, "correction-identity-shape", bool(shape), "Option A correction carries exact lowercase full commit/tree IDs")
    if shape:
        actual = git_stdout(args.repo_root, ["rev-parse", f"{revision}^{{tree}}"])
        ok &= add(checks, "correction-tree-matches-git", actual == tree,
                  "Option A revision resolves to its declared tree")
        base_actual = git_stdout(args.repo_root, ["rev-parse", f"{args.base_revision}^{{tree}}"])
        ancestry = subprocess.run(["git", "merge-base", "--is-ancestor", args.base_revision, revision],
                                  cwd=args.repo_root, capture_output=True).returncode == 0
        ok &= add(checks, "validated-base-retained", base_actual == args.base_tree and ancestry,
                  "validated Forge base commit/tree is retained as an ancestor")
    else:
        ok &= add(checks, "correction-tree-matches-git", False, "tree cannot be validated without exact identity")
        ok &= add(checks, "validated-base-retained", False, "base ancestry cannot be validated without exact identity")

    controller = git_file(args.repo_root, revision, "plugins/forge-vst3/src/controller.rs") if shape else None
    lib = git_file(args.repo_root, revision, "plugins/forge-vst3/src/lib.rs") if shape else None
    ok &= add(checks, "forge-source-readable", controller is not None and lib is not None,
              "controller.rs and lib.rs are readable at the exact correction")
    if controller and lib:
        program = region(controller, "PROGRAM => (", "_ => unreachable!()")
        program_shape = ("ParameterFlags::kIsList" in program and "ParameterFlags::kIsProgramChange" in program
                         and "ParameterFlags::kCanAutomate" not in program)
        ok &= add(checks, "program-automation-flag-withdrawn", program_shape,
                  "Factory Program retains list/program-change identity but does not expose kCanAutomate")
        continuous = region(controller, "0..=6 =>", "WHEEL =>")
        wheel = region(controller, "WHEEL =>", "PROGRAM =>")
        continuous_ok = ("ParameterFlags::kCanAutomate" in continuous and wheel.count("ParameterFlags::kCanAutomate") >= 3)
        ok &= add(checks, "continuous-automation-flags-retained", continuous_ok,
                  "continuous scalar, wheel, pressure and bend parameters retain kCanAutomate")
        ids_ok = True
        for name, value in EXPECTED_PARAM_IDS.items():
            if not re.search(r"const\s+" + re.escape(name) + r"\s*:\s*ParamID\s*=\s*" + re.escape(value) + r"\s*;", lib):
                ids_ok = False
        order_ok = "ID_PROGRAM_CHANGE" in lib and lib.find("ID_FILTER1_CUTOFF") < lib.find("ID_PROGRAM_CHANGE")
        ok &= add(checks, "parameter-ids-preserved", ids_ok and order_ok,
                  "all append-only host automation IDs, including the program ID, keep their exact values")
        selection_shape = all(token in controller for token in ("select_factory_preset", "getProgramName", "kIsProgramChange"))
        ok &= add(checks, "program-selection-state-shape-retained", selection_shape,
                  "factory program selection/list/state source shape remains present")
    else:
        for code, detail in (
            ("program-automation-flag-withdrawn", "program flags cannot be inspected"),
            ("continuous-automation-flags-retained", "continuous flags cannot be inspected"),
            ("parameter-ids-preserved", "parameter IDs cannot be inspected"),
            ("program-selection-state-shape-retained", "program selection shape cannot be inspected"),
        ):
            ok &= add(checks, code, False, detail)

    effects = data.get("source_effects") if isinstance(data.get("source_effects"), dict) else {}
    missing_effects = [key for key in REQUIRED_EFFECTS if not substantive(effects.get(key))]
    ok &= add(checks, "source-effect-evidence", not missing_effects,
              "all Option A source-effect accounts are substantive" if not missing_effects else "missing source-effect evidence: " + ", ".join(missing_effects))

    matrix = data.get("compatibility_matrix") if isinstance(data.get("compatibility_matrix"), dict) else {}
    missing = sorted(REQUIRED_ROWS - set(matrix))
    row_shape = not missing
    incomplete = []
    for key in REQUIRED_ROWS & set(matrix):
        row = matrix.get(key)
        if not isinstance(row, dict) or row.get("status") != "passed" or not substantive(row.get("evidence")):
            row_shape = False
            incomplete.append(key)
    detail = "all Option A compatibility rows pass with substantive evidence"
    if missing:
        detail = "missing compatibility rows: " + ", ".join(missing)
    elif incomplete:
        detail = "incomplete compatibility rows: " + ", ".join(incomplete)
    ok &= add(checks, "compatibility-matrix-complete", row_shape, detail)

    report = {
        "schema_version": 1,
        "tool": "check_forge_option_a",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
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
    print("NOTE: interim Option A compatibility validation only; compatibility acceptance and publication approval remain separate")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
