"""Fixture tests for check_isolated_correction_evidence.py (Python 3.10+)."""

import copy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "check_isolated_correction_evidence.py"
REPO = Path(__file__).resolve().parents[2]
BASE = "dbef78e2648715077db70e86d5e25525b2e9f67b"
BASE_TREE = "de43f42588433b22e4ded63c35d5483a8f420d6e"
DEVICE_ROWS = {
    "fresh_profile_boot_default": {"observed_output": "endpoint"},
    "remember_named_output_restart": {"observed_output": "endpoint"},
    "missing_remembered_output_restart_default_fallback": {"observed_output": "endpoint", "warning_visible": True},
    "no_output_null_warning_retry": {"warning_visible": True, "retry_visible": True},
    "unplug_during_playback_visible_loss": {"witness": "capture"},
    "replug_recovery_or_retry": {"witness": "capture"},
    "settings_retry_restores_without_restart": {"observed_output": "endpoint"},
    "explicit_null_project_transition_preserved": {"witness": "capture"},
    "unflushed_output_memory_project_transition": {"witness": "capture"},
    "settings_reflects_remembered_output": {"witness": "capture"},
    "retry_output_targets_remembered_device": {"observed_output": "endpoint"},
    "settings_missing_device_choice_visible": {"witness": "capture"},
    "settings_refresh_matches_stable_id_then_name": {"witness": "capture"},
    "failed_apply_preserves_memory": {"witness": "capture"},
    "explicit_apply_default_may_clear_memory": {"witness": "capture"},
    "pending_edits_non_destructive": {"witness": "capture"},
}
HELP_ROWS = {
    "help_menu_scale_100_no_overlap": {"measured_gap_px": 8},
    "help_menu_scale_125_no_collision": {"measured_gap_px": 8},
    "help_menu_scale_150_no_overlap": {"measured_gap_px": 8},
    "keyboard_f12_opens_overlay": {"witness": "capture"},
    "keyboard_menu_activation": {"witness": "capture"},
    "mouse_menu_activation_regression": {"witness": "capture"},
}
EFFECTS = {
    "device-recovery": ("apply_persists_device_identity", "boot_remembered_default_null_order", "fallback_warning_retry", "no_audio_thread_io", "project_transition_preserves_audio_intent", "settings_retry_targets_memory", "settings_identity_selection_and_missing_visibility", "non_destructive_failures_and_pending_edits", "explicit_default_clear_semantics"),
    "help-f12": ("shortcut_hint_spacing", "menu_activation_preserved", "diagnostics_overlay_preserved"),
}
ROWS = {"device-recovery": DEVICE_ROWS, "help-f12": HELP_ROWS}


def git(repo, *args):
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, check=True)


def make_correction(tmp):
    worktree = tmp / "wt"
    subprocess.run(["git", "worktree", "add", "--detach", str(worktree), BASE], cwd=REPO,
                   capture_output=True, text=True, check=True)
    path = worktree / "README.md"
    path.write_text(path.read_text(encoding="utf-8") + "\nisolated fixture\n", encoding="utf-8")
    git(worktree, "add", "README.md")
    git(worktree, "commit", "-m", "isolated evidence fixture")
    revision = git(worktree, "rev-parse", "HEAD").stdout.strip()
    tree = git(worktree, "rev-parse", "HEAD^{tree}").stdout.strip()
    return worktree, revision, tree


def evidence(profile, revision, tree):
    return {
        "schema_version": 1,
        "profile": profile,
        "correction": {"revision": revision, "tree": tree, "base_revision": BASE, "base_tree": BASE_TREE,
                       "evidence": "Windows correction evidence"},
        "source_effects": {key: f"effect evidence {key}" for key in EFFECTS[profile]},
        "tests": [{"name": "fixture_regression", "status": "passed", "evidence": "test command evidence"}],
        "physical_matrix": {key: {"status": "passed", "evidence": f"physical evidence {key}", **fields}
                            for key, fields in ROWS[profile].items()},
    }


def run(data, profile, tmp, name):
    src = tmp / f"{name}.json"
    src.write_text(json.dumps(data), encoding="utf-8")
    return subprocess.run([sys.executable, "-B", str(SCRIPT), str(src), "--profile", profile, "--repo-root", str(REPO)],
                          capture_output=True, text=True)


def expect(name, condition, detail):
    if not condition:
        raise AssertionError(f"{name}: {detail}")
    print(f"PASS {name}")


def main():
    tmp = Path(tempfile.mkdtemp(prefix="isolated-correction-fixtures-"))
    worktree = None
    try:
        worktree, revision, tree = make_correction(tmp)
        for profile in ("device-recovery", "help-f12"):
            result = run(evidence(profile, revision, tree), profile, tmp, f"valid-{profile}")
            expect(f"valid-{profile}", result.returncode == 0, result.stdout + result.stderr)

        invalid = evidence("device-recovery", revision, tree)
        invalid["physical_matrix"].pop("unplug_during_playback_visible_loss")
        result = run(invalid, "device-recovery", tmp, "missing-unplug")
        expect("missing-unplug-row-rejected", result.returncode == 1 and "unplug_during_playback_visible_loss" in result.stdout, result.stdout + result.stderr)

        invalid = evidence("device-recovery", revision, tree)
        invalid["physical_matrix"]["no_output_null_warning_retry"]["warning_visible"] = False
        result = run(invalid, "device-recovery", tmp, "warning-false")
        expect("missing-warning-rejected", result.returncode == 1 and "warning_visible" in result.stdout, result.stdout + result.stderr)

        invalid = evidence("help-f12", revision, tree)
        invalid["physical_matrix"]["help_menu_scale_125_no_collision"]["measured_gap_px"] = 0
        result = run(invalid, "help-f12", tmp, "zero-gap")
        expect("zero-gap-rejected", result.returncode == 1 and "measured_gap_px" in result.stdout, result.stdout + result.stderr)

        invalid = evidence("help-f12", revision, tree)
        invalid["profile"] = "device-recovery"
        result = run(invalid, "help-f12", tmp, "wrong-profile")
        expect("wrong-profile-rejected", result.returncode == 1 and "profile-match" in result.stdout, result.stdout + result.stderr)

        invalid = evidence("device-recovery", revision, tree)
        invalid["tests"] = []
        result = run(invalid, "device-recovery", tmp, "no-tests")
        expect("missing-test-evidence-rejected", result.returncode == 1 and "test-evidence" in result.stdout, result.stdout + result.stderr)

        invalid = evidence("device-recovery", revision, tree)
        invalid["correction"]["base_revision"] = "f92979da49343cd9c739439d4b2fa7e89d178b4a"
        invalid["correction"]["base_tree"] = "f49b14386ff4fc475e501f243b290cb473018eef"
        result = run(invalid, "device-recovery", tmp, "wrong-base")
        expect("wrong-base-rejected", result.returncode == 1 and "base-retained" in result.stdout, result.stdout + result.stderr)
    finally:
        if worktree is not None:
            subprocess.run(["git", "worktree", "remove", "--force", str(worktree)], cwd=REPO,
                           capture_output=True, text=True)
        shutil.rmtree(tmp, ignore_errors=True)
    print("isolated-correction fixtures: 8 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
