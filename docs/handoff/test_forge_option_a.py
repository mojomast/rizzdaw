"""Fixture tests for check_forge_option_a.py (Python 3.10+)."""

import copy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "check_forge_option_a.py"
REPO = Path(__file__).resolve().parents[2]
BASE = "46686f7f541402cce917b78e6fd0a8ad586745d8"
BASE_TREE = "26e933dea3a41b9145b50706a5adffb0df9aae94"
ROWS = (
    "program_parameter_info_nonautomatable",
    "continuous_parameter_ids_and_flags_preserved",
    "factory_program_selection_recall",
    "saved_state_program_value_compatible",
    "continuous_automation_envelope_preserved",
    "legacy_program_lane_inventory",
    "migration_limitation_documented",
)
EFFECTS = (
    "program_automation_withdrawn",
    "program_selection_state_preserved",
    "continuous_ids_automation_preserved",
    "saved_state_compatibility",
    "migration_inventory",
)


def git(repo, *args):
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, check=True)


def make_option_a(tmp, mutate=None):
    worktree = tmp / "wt"
    subprocess.run(["git", "worktree", "add", "--detach", str(worktree), BASE], cwd=REPO,
                   capture_output=True, text=True, check=True)
    path = worktree / "plugins/forge-vst3/src/controller.rs"
    source = path.read_text(encoding="utf-8")
    old = """                ParameterFlags::kCanAutomate
                    | ParameterFlags::kIsList
                    | ParameterFlags::kIsProgramChange,"""
    new = """                ParameterFlags::kIsList
                    | ParameterFlags::kIsProgramChange,"""
    if old not in source:
        raise AssertionError("program flags marker missing")
    source = source.replace(old, new, 1)
    if mutate == "continuous-withdrawn":
        source = source.replace("(d.key, d.unit, 0, ParameterFlags::kCanAutomate)", "(d.key, d.unit, 0, 0)", 1)
    path.write_text(source, encoding="utf-8")
    git(worktree, "add", "plugins/forge-vst3/src/controller.rs")
    git(worktree, "commit", "-m", f"option A fixture {mutate or 'valid'}")
    revision = git(worktree, "rev-parse", "HEAD").stdout.strip()
    tree = git(worktree, "rev-parse", "HEAD^{tree}").stdout.strip()
    return worktree, revision, tree


def evidence(revision, tree):
    return {
        "schema_version": 1,
        "correction": {"revision": revision, "tree": tree, "evidence": "Plugin correction evidence"},
        "source_effects": {key: f"effect evidence {key}" for key in EFFECTS},
        "compatibility_matrix": {key: {"status": "passed", "evidence": f"compatibility evidence {key}"} for key in ROWS},
    }


def run(data, tmp, name):
    src = tmp / f"{name}.json"
    src.write_text(json.dumps(data), encoding="utf-8")
    return subprocess.run([sys.executable, "-B", str(SCRIPT), str(src), "--repo-root", str(REPO),
                           "--base-revision", BASE, "--base-tree", BASE_TREE], capture_output=True, text=True)


def expect(name, condition, detail):
    if not condition:
        raise AssertionError(f"{name}: {detail}")
    print(f"PASS {name}")


def main():
    tmp = Path(tempfile.mkdtemp(prefix="forge-option-a-fixtures-"))
    worktree = None
    try:
        worktree, revision, tree = make_option_a(tmp)
        result = run(evidence(revision, tree), tmp, "valid")
        expect("valid-option-a-evidence", result.returncode == 0, result.stdout + result.stderr)

        result = run(evidence(BASE, BASE_TREE), tmp, "baseline")
        expect("automatable-baseline-rejected", result.returncode == 1 and "program-automation-flag-withdrawn" in result.stdout, result.stdout + result.stderr)

        invalid = evidence(revision, tree)
        invalid["compatibility_matrix"].pop("legacy_program_lane_inventory")
        result = run(invalid, tmp, "missing-inventory")
        expect("missing-lane-inventory-rejected", result.returncode == 1 and "legacy_program_lane_inventory" in result.stdout, result.stdout + result.stderr)

        invalid = evidence(revision, tree)
        invalid["compatibility_matrix"]["saved_state_program_value_compatible"]["status"] = "not_run"
        result = run(invalid, tmp, "unrun-state")
        expect("unrun-saved-state-row-rejected", result.returncode == 1 and "saved_state_program_value_compatible" in result.stdout, result.stdout + result.stderr)

        git(worktree, "reset", "--hard", BASE)
        subprocess.run(["git", "worktree", "remove", "--force", str(worktree)], cwd=REPO,
                       capture_output=True, text=True)
        worktree, badrev, badtree = make_option_a(tmp / "second", mutate="continuous-withdrawn")
        result = run(evidence(badrev, badtree), tmp, "continuous-withdrawn")
        expect("continuous-withdrawal-rejected", result.returncode == 1 and "continuous-automation-flags-retained" in result.stdout, result.stdout + result.stderr)
    finally:
        if worktree is not None:
            subprocess.run(["git", "worktree", "remove", "--force", str(worktree)], cwd=REPO,
                           capture_output=True, text=True)
        shutil.rmtree(tmp, ignore_errors=True)
    print("forge-option-a fixtures: 5 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
