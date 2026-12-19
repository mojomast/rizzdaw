"""Validate a final RC4 source-to-result composition manifest.

Python 3.10+. This checker defines the Release Engineering acceptance contract
for the Windows integrator's combined-candidate manifest. It validates exact
input accounting, artifact/provenance fields, evidence reuse versus
invalidation, and rollback/compatibility evidence references. It does not
replace exact artifact verification.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys

TOOL = "check_composition_manifest"
SCHEMA_VERSION = 1
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
EXPECTED_INPUT_PINS = {
    "rc3-base": ("ade891149c697030cdfde09803f814e01df3aea9", "0791f229611c7080d7b42bb38e301d26bf5cb711"),
    "rc4-notices": ("5d9d135c8208e25f34d82620c402f4c2a929adff", "089fcb7ad8bb5225a3ac34dfc68b35344a802374"),
    "audio-default": ("443e20fd214403cba4f31fed530755ca6edb4dae", "5a85b7e813952aab7c45c6b9e011b80bb1857eef"),
    "template-location": ("dbef78e2648715077db70e86d5e25525b2e9f67b", "de43f42588433b22e4ded63c35d5483a8f420d6e"),
    "ui-zoom": ("cd13478def4e20f13527809556d20b49c7e7984e", "bdbd2bea4c418d1d24c8b4c1282fbf6e8bcd3903"),
}
EXPECTED_INPUTS = {
    "rc3-base": "included",
    "rc4-notices": "included",
    "usability-input": "included",
    "audio-default": "included",
    "template-location": "included",
    "ui-zoom": "included",
}
STALE_OVERLAY_REVISIONS = {
    "23ca8cd44ab9edddb1097e459dcffd70b8cd0532",
    "c7baa239fa360b807dc373ed06c2337f4d397d56",
    "459c0d22cc60a8197f99c2b5efbe66991731b4a8",
    "6e0dcf74962b4d1f542158fbfc4ac8b874fa767e",
}
REQUIRED_REUSE_IDS = {
    "rc4-notices-payload",
    "posix-archive-producer",
    "dependency-inventory",
    "rune-git-source-review",
    "rc3-compatibility-rollback",
}
DISPOSITIONS = {"reused", "reused-bit-identical", "invalidated", "regenerated", "not-applicable"}


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def load_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8")), None
    except (OSError, json.JSONDecodeError) as exc:
        return None, str(exc)


def git_is_ancestor(repo, ancestor, descendant):
    try:
        result = subprocess.run(
            ["git", "merge-base", "--is-ancestor", ancestor, descendant],
            cwd=repo, capture_output=True, text=True, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return result.returncode == 0


def git_object(repo, revision, kind):
    try:
        result = subprocess.run(
            ["git", "rev-parse", f"{revision}^{{{kind}}}"],
            cwd=repo, capture_output=True, text=True, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    return result.stdout.strip() if result.returncode == 0 else None


def nonblank(value):
    return isinstance(value, str) and bool(value.strip())


def substantive_evidence(value):
    if not nonblank(value):
        return False
    for inner in re.findall(r"<([^<>]+)>", value):
        lowered = inner.lower()
        if lowered.startswith(("http://", "https://")):
            scheme_end = lowered.find("://") + 3
            if len(lowered) > scheme_end and not any(char.isspace() for char in lowered):
                continue
        if inner == "id" and ".rune_<id>.rizz" in value:
            continue
        return False
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--repo-root", type=Path, help="optional repository used to verify input revisions/trees")
    parser.add_argument("--expect-candidate-revision", help="externally verified final candidate revision")
    parser.add_argument("--expect-candidate-tree", help="externally verified final candidate tree")
    parser.add_argument("--expect-artifact-sha256", help="externally measured final ZIP SHA-256")
    parser.add_argument("--expect-artifact-bytes", type=int, help="externally measured final ZIP byte count")
    parser.add_argument("--expected-usability-input", help="externally accepted exact usability successor input revision")
    parser.add_argument("--expected-template-location-input", help="externally accepted exact template-location successor input revision")
    parser.add_argument("--expected-template-location-tree", help="externally accepted exact template-location successor input tree")
    parser.add_argument("--expected-device-memory-input", help="externally accepted exact device-memory successor input revision")
    parser.add_argument("--expected-device-memory-tree", help="externally accepted exact device-memory successor input tree")
    parser.add_argument("--expected-menu-hint-input", help="externally accepted exact menu-hint successor input revision")
    parser.add_argument("--expected-menu-hint-tree", help="externally accepted exact menu-hint successor input tree")
    parser.add_argument("--expected-overlay-checker-revision", help="externally reviewed exact successor-aware overlay checker revision")
    parser.add_argument("--expected-welcome-successor-revision", help="independently Linux-reviewed exact Welcome successor commit")
    parser.add_argument("--expected-welcome-successor-tree", help="independently Linux-reviewed exact Welcome successor tree")
    parser.add_argument("--expected-welcome-successor-blob", help="independently Linux-reviewed exact Welcome welcome.rs blob")
    parser.add_argument("--expected-usability-r3", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.expected_usability_input and args.expected_usability_r3 and args.expected_usability_input.lower() != args.expected_usability_r3.lower():
        print("ERROR: --expected-usability-input conflicts with deprecated --expected-usability-r3", file=sys.stderr)
        return 2
    args.expected_usability_input = (args.expected_usability_input or args.expected_usability_r3 or "").lower() or None
    args.expected_template_location_input = (args.expected_template_location_input or "").lower() or None
    args.expected_template_location_tree = (args.expected_template_location_tree or "").lower() or None
    if args.expected_template_location_input and HEX40.fullmatch(args.expected_template_location_input) is None:
        print("ERROR: --expected-template-location-input must be a full lowercase hexadecimal commit", file=sys.stderr)
        return 2
    if args.expected_template_location_tree and HEX40.fullmatch(args.expected_template_location_tree) is None:
        print("ERROR: --expected-template-location-tree must be a full lowercase hexadecimal tree", file=sys.stderr)
        return 2
    if bool(args.expected_template_location_input) != bool(args.expected_template_location_tree):
        print("ERROR: --expected-template-location-input and --expected-template-location-tree must be supplied together", file=sys.stderr)
        return 2
    args.expected_device_memory_input = (args.expected_device_memory_input or "").lower() or None
    args.expected_device_memory_tree = (args.expected_device_memory_tree or "").lower() or None
    if args.expected_device_memory_input and HEX40.fullmatch(args.expected_device_memory_input) is None:
        print("ERROR: --expected-device-memory-input must be a full lowercase hexadecimal commit", file=sys.stderr)
        return 2
    if args.expected_device_memory_tree and HEX40.fullmatch(args.expected_device_memory_tree) is None:
        print("ERROR: --expected-device-memory-tree must be a full lowercase hexadecimal tree", file=sys.stderr)
        return 2
    if bool(args.expected_device_memory_input) != bool(args.expected_device_memory_tree):
        print("ERROR: --expected-device-memory-input and --expected-device-memory-tree must be supplied together", file=sys.stderr)
        return 2
    if args.expected_device_memory_input and not args.expected_template_location_input:
        print("ERROR: --expected-device-memory-input requires --expected-template-location-input because the overlay witness requires both", file=sys.stderr)
        return 2
    args.expected_menu_hint_input = (args.expected_menu_hint_input or "").lower() or None
    args.expected_menu_hint_tree = (args.expected_menu_hint_tree or "").lower() or None
    args.expected_overlay_checker_revision = (args.expected_overlay_checker_revision or "").lower() or None
    if args.expected_menu_hint_input and HEX40.fullmatch(args.expected_menu_hint_input) is None:
        print("ERROR: --expected-menu-hint-input must be a full lowercase hexadecimal commit", file=sys.stderr)
        return 2
    if args.expected_menu_hint_tree and HEX40.fullmatch(args.expected_menu_hint_tree) is None:
        print("ERROR: --expected-menu-hint-tree must be a full lowercase hexadecimal tree", file=sys.stderr)
        return 2
    if bool(args.expected_menu_hint_input) != bool(args.expected_menu_hint_tree):
        print("ERROR: --expected-menu-hint-input and --expected-menu-hint-tree must be supplied together", file=sys.stderr)
        return 2
    if args.expected_overlay_checker_revision and HEX40.fullmatch(args.expected_overlay_checker_revision) is None:
        print("ERROR: --expected-overlay-checker-revision must be a full lowercase hexadecimal commit", file=sys.stderr)
        return 2
    args.expected_welcome_successor_revision = (args.expected_welcome_successor_revision or "").lower() or None
    args.expected_welcome_successor_tree = (args.expected_welcome_successor_tree or "").lower() or None
    args.expected_welcome_successor_blob = (args.expected_welcome_successor_blob or "").lower() or None
    welcome_values = (args.expected_welcome_successor_revision, args.expected_welcome_successor_tree, args.expected_welcome_successor_blob)
    if any(welcome_values) and not all(welcome_values):
        print("ERROR: --expected-welcome-successor-revision, --expected-welcome-successor-tree and --expected-welcome-successor-blob must be supplied together", file=sys.stderr)
        return 2
    if any(value and HEX40.fullmatch(value) is None for value in welcome_values):
        print("ERROR: expected Welcome successor commit/tree/blob values must be full lowercase hexadecimal object IDs", file=sys.stderr)
        return 2
    if args.expected_overlay_checker_revision in {"a2ff112f7c7046b1724127734b4ec2ac06cb5518", "69f2387435b2b0c764256d812196d655132ec087"} and not all(welcome_values):
        print("ERROR: successor-aware overlay a2ff112f/69f23874 requires all three independent --expected-welcome-successor pins", file=sys.stderr)
        return 2
    if not args.manifest.is_file():
        print("ERROR: manifest must be a file", file=sys.stderr)
        return 2
    if args.json and args.json.resolve() == args.manifest.resolve():
        print("ERROR: --json must not overwrite the input manifest", file=sys.stderr)
        return 2
    if args.repo_root and not args.repo_root.is_dir():
        print("ERROR: --repo-root must be a directory", file=sys.stderr)
        return 2

    checks = []
    ok = True
    data, error = load_json(args.manifest)
    ok &= add(checks, "manifest-json-readable", data is not None,
              "manifest JSON is readable" if data is not None else f"manifest JSON is unreadable: {error}")
    if not isinstance(data, dict):
        data = {}

    release = data.get("release") if isinstance(data.get("release"), dict) else {}
    ok &= add(checks, "release-version", release.get("version") == "0.9.1", "manifest declares release version 0.9.1")
    candidate_rev = release.get("candidate_revision")
    candidate_tree = release.get("candidate_tree")
    ok &= add(checks, "candidate-revision-shape", isinstance(candidate_rev, str) and HEX40.match(candidate_rev) is not None,
              "final candidate revision is an exact lowercase commit hash")
    ok &= add(checks, "candidate-tree-shape", isinstance(candidate_tree, str) and HEX40.match(candidate_tree) is not None,
              "final candidate tree is an exact lowercase tree hash")
    if args.expect_candidate_revision:
        ok &= add(checks, "candidate-revision-match", candidate_rev == args.expect_candidate_revision.lower(),
                  "manifest candidate revision matches externally verified build input")
    if args.expect_candidate_tree:
        ok &= add(checks, "candidate-tree-match", candidate_tree == args.expect_candidate_tree.lower(),
                  "manifest candidate tree matches externally verified build input")
    ok &= add(checks, "publication-hold-preserved", release.get("publication_hold") is True,
              "manifest preserves publication HOLD pending owner authorization")
    if args.repo_root and isinstance(candidate_rev, str) and HEX40.match(candidate_rev):
        actual_tree = git_object(args.repo_root, candidate_rev, "tree")
        tree_ok = actual_tree == candidate_tree
        ok &= add(checks, "candidate-tree-matches-git", tree_ok,
                  "candidate revision/tree match git object evidence" if tree_ok else f"candidate tree mismatch or object missing: {actual_tree}")

    inputs = data.get("inputs") if isinstance(data.get("inputs"), list) else []
    by_id = {}
    shape_ok = True
    decisions = {}
    for item in inputs:
        if not isinstance(item, dict):
            shape_ok = False
            continue
        ident = item.get("id")
        if not nonblank(ident) or ident in by_id:
            shape_ok = False
            continue
        by_id[ident] = item
        decision = item.get("include_decision")
        decisions[ident] = decision
        for field in ("role", "revision", "tree", "evidence"):
            if not substantive_evidence(item.get(field)):
                shape_ok = False
        if decision == "included":
            if not (isinstance(item.get("revision"), str) and HEX40.match(item["revision"])):
                shape_ok = False
            if not (isinstance(item.get("tree"), str) and HEX40.match(item["tree"])):
                shape_ok = False
            mode = item.get("inclusion_mode")
            if mode not in {"ancestor", "exact-path-delta"} or not substantive_evidence(item.get("inclusion_evidence")):
                shape_ok = False
            if mode == "exact-path-delta":
                paths = item.get("changed_paths")
                if (not isinstance(paths, list) or not paths or not all(nonblank(path) for path in paths)
                        or not substantive_evidence(item.get("path_delta_evidence"))):
                    shape_ok = False
            required_tests = item.get("required_tests")
            if not isinstance(required_tests, list) or not all(nonblank(test) for test in required_tests):
                shape_ok = False
            effects = item.get("path_effects")
            if (not isinstance(effects, list) or not all(
                    isinstance(effect, dict) and nonblank(effect.get("path")) and substantive_evidence(effect.get("evidence"))
                    for effect in effects)):
                shape_ok = False
            if item.get("id") == "usability-input":
                acceptance = item.get("acceptance_evidence")
                required_acceptance = (
                    "checkpoint_ordering",
                    "recovery_selection",
                    "real_restore",
                    "layout_nonoverlap",
                    "invalid_torn_stale_controls",
                    "guarded_save_continuity",
                    "worker_correctness",
                    "focused_regression",
                )
                if (not isinstance(acceptance, dict)
                        or not all(substantive_evidence(acceptance.get(key)) for key in required_acceptance)):
                    shape_ok = False
    ok &= add(checks, "input-row-shape", shape_ok, "input rows are unique and carry role, exact revision/tree, and inclusion evidence distinct from tree identity")
    expected_inputs = dict(EXPECTED_INPUTS)
    if args.expected_device_memory_input:
        expected_inputs["device-memory"] = "included"
    if args.expected_menu_hint_input:
        expected_inputs["menu-hint-align"] = "included"
    missing = sorted(set(expected_inputs) - set(by_id))
    ok &= add(checks, "expected-inputs-accounted", not missing,
              "all expected RC4 inputs are included or explicitly excluded" if not missing else "unaccounted inputs: " + ", ".join(missing))
    decision_ok = True
    for ident, expected in expected_inputs.items():
        if ident not in decisions:
            continue
        allowed = {expected} if isinstance(expected, str) else expected
        if decisions[ident] not in allowed:
            decision_ok = False
    ok &= add(checks, "input-decisions-valid", decision_ok,
              "RC3/notices/usability successor and all declared post-R2 inputs are included in the current final scope")
    pin_ok = True
    for ident, (expected_rev, expected_tree) in EXPECTED_INPUT_PINS.items():
        item = by_id.get(ident)
        if ident == "template-location" and args.expected_template_location_input:
            if item and (item.get("revision") != args.expected_template_location_input
                         or item.get("tree") != args.expected_template_location_tree):
                pin_ok = False
        elif item and (item.get("revision") != expected_rev or item.get("tree") != expected_tree):
            pin_ok = False
    if args.expected_device_memory_input:
        item = by_id.get("device-memory", {})
        if item.get("revision") != args.expected_device_memory_input or item.get("tree") != args.expected_device_memory_tree:
            pin_ok = False
    if args.expected_menu_hint_input:
        item = by_id.get("menu-hint-align", {})
        if item.get("revision") != args.expected_menu_hint_input or item.get("tree") != args.expected_menu_hint_tree:
            pin_ok = False
    if args.expected_usability_input:
        item = by_id.get("usability-input", {})
        if item.get("revision") != args.expected_usability_input:
            pin_ok = False
    ok &= add(checks, "input-pins-match-verified-evidence", pin_ok,
              "fixed input rows match the verified RC3/RC4/post-R2 pins and any externally accepted usability successor pin")
    template_tests = by_id.get("template-location", {}).get("required_tests", [])
    if not isinstance(template_tests, list):
        template_tests = []
    ok &= add(checks, "template-in-place-save-test-gate", "open_adopts_save_target_and_saves_in_place" in template_tests,
              "combined gate explicitly requires the restored template-location in-place-save regression test")
    notice_effects = by_id.get("rc4-notices", {}).get("path_effects", [])
    if not isinstance(notice_effects, list):
        notice_effects = []
    notice_paths = {effect.get("path") for effect in notice_effects if isinstance(effect, dict)}
    ok &= add(checks, "rc4-notices-path-effects", {"scripts/package.ps1", "scripts/package-readme.md"} <= notice_paths,
              "RC4 notices inclusion accounts for the actual README reproducibility path effects, not only the input tree")
    if args.repo_root:
        git_ok = True
        inclusion_ok = True
        for ident, item in by_id.items():
            if item.get("include_decision") != "included":
                continue
            tree = git_object(args.repo_root, item.get("revision", ""), "tree")
            if tree != item.get("tree"):
                git_ok = False
            if item.get("inclusion_mode") == "ancestor" and isinstance(candidate_rev, str) and HEX40.match(candidate_rev):
                if not git_is_ancestor(args.repo_root, item.get("revision", ""), candidate_rev):
                    inclusion_ok = False
        ok &= add(checks, "input-trees-match-git", git_ok, "included input revisions/trees match git object evidence")
        ok &= add(checks, "ancestor-input-inclusion", inclusion_ok,
                  "inputs declared as ancestor inclusions are ancestors of the final candidate; non-ancestor inputs must use exact path/delta evidence")

    composition = data.get("composition") if isinstance(data.get("composition"), dict) else {}
    order = composition.get("integration_order")
    included_ids = {ident for ident, item in by_id.items() if item.get("include_decision") == "included"}
    order_shape_ok = isinstance(order, list) and bool(order) and all(isinstance(item, str) for item in order)
    order_ok = (order_shape_ok and len(order) == len(set(order))
                and set(order) == included_ids)
    ok &= add(checks, "integration-order", order_ok, "composition integration order exactly covers each included input once and no excluded input")
    events = composition.get("integration_events")
    events_ok = isinstance(events, list) and bool(events)
    if events_ok:
        for row in events:
            if not isinstance(row, dict):
                events_ok = False
                continue
            if (row.get("input_id") not in by_id or not isinstance(row.get("revision"), str)
                    or HEX40.match(row["revision"]) is None or not nonblank(row.get("action"))
                    or not substantive_evidence(row.get("evidence"))):
                events_ok = False
    if isinstance(events, list) and not any(
        isinstance(row, dict) and row.get("input_id") == "template-location" for row in events
    ):
        events_ok = False
    ok &= add(checks, "integration-events-ancestry-distinct", events_ok,
              "integration events record exact merge/cherry-pick/restoration revisions separately from declared input order and include template-location correction integration evidence")
    for flag in ("lockfiles_changed", "dependency_manifests_changed", "product_code_changed"):
        ok &= add(checks, flag.replace("_", "-"), isinstance(composition.get(flag), bool), f"composition declares {flag} as boolean")
    conflicts = composition.get("conflict_resolutions")
    conflict_ok = isinstance(conflicts, list) and all(
        isinstance(row, dict) and nonblank(row.get("path")) and nonblank(row.get("resolution")) and substantive_evidence(row.get("evidence"))
        for row in conflicts
    )
    ok &= add(checks, "conflict-resolutions", conflict_ok, "every conflicting path has resolution and review evidence")
    conflict_paths = {row.get("path") for row in conflicts if isinstance(row, dict)} if isinstance(conflicts, list) else set()
    if args.expected_template_location_input:
        ok &= add(checks, "welcome-manual-conflict-resolution", "experimental/rune/src/studio/welcome.rs" in conflict_paths,
                  "composition explicitly records the independent manual welcome.rs resolution retaining both R4 recovery helpers and template wrap_notice")
    if args.expected_device_memory_input:
        required = {"experimental/rune/src/studio/session.rs", "experimental/rune/src/studio/settings.rs"}
        missing = sorted(required - conflict_paths)
        ok &= add(checks, "audio-manual-conflict-resolutions", not missing,
                  "composition explicitly records manual audio/zoom/template test-merge resolutions" if not missing else "missing manual audio conflict-resolution rows: " + ", ".join(missing))
    extras = composition.get("extra_files")
    extras_ok = isinstance(extras, list) and all(
        isinstance(row, dict) and nonblank(row.get("path")) and nonblank(row.get("source")) and nonblank(row.get("reason"))
        for row in extras
    )
    ok &= add(checks, "extra-files-accounted", extras_ok, "every extra file has source and reason")

    overlay = composition.get("overlay_witness") if isinstance(composition.get("overlay_witness"), dict) else {}
    overlay_command = overlay.get("command")
    location_successor = bool(args.expected_template_location_input)
    overlay_revision = str(overlay.get("checker_revision") or "").lower()
    if location_successor:
        revision_ok = (HEX40.fullmatch(overlay_revision) is not None
                       and not any(overlay_revision.startswith(stale) for stale in STALE_OVERLAY_REVISIONS)
                       and args.expected_overlay_checker_revision is not None
                       and overlay_revision == args.expected_overlay_checker_revision)
    else:
        expected_overlay_revision = args.expected_overlay_checker_revision or "c7baa239fa360b807dc373ed06c2337f4d397d56"
        revision_ok = overlay_revision == expected_overlay_revision
    overlay_ok = (overlay.get("checker") == "docs/handoff/check_091_overlay.py"
                  and revision_ok
                  and overlay.get("profile") == "r4-inputs"
                  and overlay.get("passed") is True
                  and isinstance(overlay_command, str)
                  and isinstance(candidate_rev, str) and candidate_rev in overlay_command
                  and isinstance(candidate_tree, str) and candidate_tree in overlay_command
                  and "--r4-inputs" in overlay_command
                  and (not location_successor
                       or ("--location-successor" in overlay_command
                           and args.expected_template_location_input in overlay_command
                           and args.expected_template_location_tree in overlay_command))
                  and (not args.expected_device_memory_input
                       or ("--device-memory" in overlay_command
                           and args.expected_device_memory_input in overlay_command
                           and args.expected_device_memory_tree in overlay_command))
                  and (not args.expected_menu_hint_input
                       or ("--menu-hints" in overlay_command
                           and args.expected_menu_hint_input in overlay_command
                           and args.expected_menu_hint_tree in overlay_command))
                  and (not args.expected_welcome_successor_revision
                       or (overlay.get("welcome_successor_revision") == args.expected_welcome_successor_revision
                           and overlay.get("welcome_successor_tree") == args.expected_welcome_successor_tree
                           and overlay.get("welcome_successor_blob") == args.expected_welcome_successor_blob
                           and "--welcome-successor" in overlay_command
                           and args.expected_welcome_successor_revision in overlay_command
                           and args.expected_welcome_successor_tree in overlay_command
                           and args.expected_welcome_successor_blob in overlay_command))
                  and substantive_evidence(overlay.get("evidence")))
    overlay_detail = ("composition records a passing externally reviewed successor-aware check_091_overlay.py --r4-inputs "
                      "--location-successor witness (plus --device-memory/--menu-hints and structured exact --welcome-successor pins when externally pinned) for the exact candidate commit/tree; stale 23ca8cd4/c7baa239/459c0d22/6e0dcf74 witnesses are not admissible"
                      if location_successor else
                      "composition records a passing c7baa239 check_091_overlay.py --r4-inputs witness for the exact candidate commit/tree")
    ok &= add(checks, "overlay-witness", bool(overlay_ok), overlay_detail)

    artifact = data.get("artifact") if isinstance(data.get("artifact"), dict) else {}
    artifact_sha = artifact.get("sha256")
    artifact_shape = (nonblank(artifact.get("filename")) and isinstance(artifact.get("bytes"), int)
                      and artifact.get("bytes", 0) > 0 and isinstance(artifact_sha, str) and HEX64.match(artifact_sha))
    ok &= add(checks, "artifact-identity", bool(artifact_shape), "artifact carries filename, positive byte count and exact lowercase SHA-256")
    payload_rev = artifact.get("payload_source_revision")
    ok &= add(checks, "artifact-payload-source-match", payload_rev == candidate_rev,
              "artifact payload source revision matches the final candidate revision")
    if args.expect_artifact_sha256:
        ok &= add(checks, "artifact-sha256-match", artifact_sha == args.expect_artifact_sha256.lower(),
                  "manifest artifact hash matches externally measured ZIP hash")
    if args.expect_artifact_bytes is not None:
        ok &= add(checks, "artifact-bytes-match", artifact.get("bytes") == args.expect_artifact_bytes,
                  "manifest artifact byte count matches externally measured ZIP size")
    producer = artifact.get("producer") if isinstance(artifact.get("producer"), dict) else {}
    producer_ok = (nonblank(producer.get("script")) and nonblank(producer.get("command"))
                   and isinstance(producer.get("revision"), str) and HEX40.match(producer.get("revision", ""))
                   and producer.get("raw_member_names") == "posix-forward-slash")
    ok &= add(checks, "producer-provenance", bool(producer_ok), "artifact producer script, exact revision, command and POSIX raw-name policy are recorded")
    repack = artifact.get("deterministic_repack") if isinstance(artifact.get("deterministic_repack"), dict) else {}
    repack_ok = repack.get("performed") is True and repack.get("sha256") == artifact_sha and substantive_evidence(repack.get("evidence"))
    ok &= add(checks, "deterministic-repack", bool(repack_ok), "independent deterministic repack matches the exact artifact hash")

    reuse = data.get("evidence_reuse") if isinstance(data.get("evidence_reuse"), list) else []
    reuse_rows = {}
    reuse_shape = True
    for row in reuse:
        if not isinstance(row, dict) or not nonblank(row.get("id")) or row.get("id") in reuse_rows:
            reuse_shape = False
            continue
        reuse_rows[row["id"]] = row
        if row.get("disposition") not in DISPOSITIONS or not substantive_evidence(row.get("evidence")) or not nonblank(row.get("reason")):
            reuse_shape = False
        if row.get("disposition") == "reused-bit-identical" and not substantive_evidence(row.get("comparison")):
            reuse_shape = False
    ok &= add(checks, "evidence-reuse-row-shape", reuse_shape, "evidence rows are unique, reasoned and use controlled reuse dispositions")
    missing_reuse = sorted(REQUIRED_REUSE_IDS - set(reuse_rows))
    ok &= add(checks, "required-evidence-reuse-accounted", not missing_reuse,
              "required prior-evidence classes are explicitly reused or invalidated" if not missing_reuse else "missing evidence accounting: " + ", ".join(missing_reuse))
    strict_reuse_ok = True
    for ident in ("rc4-notices-payload", "posix-archive-producer"):
        if reuse_rows.get(ident, {}).get("disposition") == "reused":
            strict_reuse_ok = False
    ok &= add(checks, "payload-producer-reuse-comparison", strict_reuse_ok,
              "notices/producer evidence is reused only with bit-identical comparison or explicitly regenerated/invalidated")
    dep_row = reuse_rows.get("dependency-inventory", {})
    deps_changed = composition.get("lockfiles_changed") is True or composition.get("dependency_manifests_changed") is True
    dep_ok = dep_row.get("disposition") in {"invalidated", "regenerated"} if deps_changed else dep_row.get("disposition") in {"reused", "reused-bit-identical", "invalidated", "regenerated"}
    ok &= add(checks, "dependency-evidence-consistency", bool(dep_ok), "dependency evidence disposition is consistent with lockfile/manifest changes")
    git_row = reuse_rows.get("rune-git-source-review", {})
    git_ok = git_row.get("disposition") in {"invalidated", "regenerated"} if deps_changed else git_row.get("disposition") in DISPOSITIONS
    ok &= add(checks, "git-review-evidence-consistency", bool(git_ok), "Rune git-source review is regenerated or invalidated when dependency inputs change")

    rollback = data.get("rollback") if isinstance(data.get("rollback"), dict) else {}
    rollback_ok = all(nonblank(rollback.get(field)) for field in ("compatibility_evidence", "upgrade_rollback_evidence", "scope"))
    ok &= add(checks, "rollback-compatibility-accounted", bool(rollback_ok), "manifest references compatibility, upgrade/rollback evidence and scope boundary")
    missing_evidence = data.get("missing_evidence")
    missing_ok = isinstance(missing_evidence, list) and all(
        isinstance(row, dict) and nonblank(row.get("id")) and nonblank(row.get("owner")) and nonblank(row.get("acceptance_criteria"))
        for row in missing_evidence
    )
    ok &= add(checks, "missing-evidence-actions", missing_ok, "every missing evidence item names owner and acceptance criteria")

    report = {
        "schema_version": SCHEMA_VERSION,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "manifest": str(args.manifest),
        "checks": checks,
        "passed_count": sum(1 for item in checks if item["status"] == "passed"),
        "failed_count": sum(1 for item in checks if item["status"] == "failed"),
        "ok": ok,
    }
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for item in checks:
        print(("PASS" if item["status"] == "passed" else "FAIL") + f" {item['code']}: {item['detail']}")
    print(f"{'ok' if ok else 'failed'}: {report['passed_count']} passed, {report['failed_count']} failed")
    print("NOTE: this validates composition/provenance accounting only; exact artifact verification remains separate")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
