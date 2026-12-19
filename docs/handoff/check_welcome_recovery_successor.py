"""Validate physical evidence for the bounded Welcome recovery rehearsal.

Python 3.10+. This checker encodes the owner-amended C1 development-rehearsal
rubric from `docs/handoff/091-convergence.md` at exact revision 9db46c4e. It
validates structured producer/QA evidence; it does not execute Windows GUI
tests. The amended rubric supersedes the former exact 20-row matrix.

Expected evidence schema (JSON object):
{
  "candidate_revision": "40 lowercase hex",
  "candidate_tree": "40 lowercase hex",
  "binary": {"bytes": positive integer, "sha256": "64 lowercase hex"},
  "geometry_tests": [{
    "name": "recovery_card_never_crosses_bottom_strip",
    "status": "passed",
    "command": "exact command",
    "exit_code": 0,
    "counts": [0, 1, 2, 4, 8],
    "notice_states": [false, true],
    "scales": [1.0, 1.25, 1.5],
    "compact_heights": [640],
    "dimension_scaling_covered": true,
    "reachability_asserted": true
  }],
  "runtime_rows": [{
    "id": "unique row id",
    "scenario": "P1|P2|C|K|E",
    "physical_width": 1920,
    "physical_height": 1080,
    "os_dpi_percent": 100,
    "logical_client_width": 1920,
    "logical_client_height": 1080,
    "zoom_percent": 100,
    "layout_width": 1920,
    "layout_height": 1080,
    "offers": 4,
    "notice": true,
    "result": "pass",
    "no_overlap": true,
    "keyboard_tested": true,
    "pointer_tested": true,
    "focus_tested": true,
    "scrolling_tested": true,
    "session_only_dismissal": true,
    "no_background_activation": true,
    "capture": "evidence reference/path/URL",
    "window_chrome": "optional documented target-window-to-client conversion"
  }],
  "restore_proof": {
    "row_id": "the P1 runtime row id",
    "clicked_recover": true,
    "restored_newest_autosave": true,
    "correct_project_selected": true,
    "original_unchanged": true,
    "guarded_save_preserved": true,
    "explicit_save_as_preserved": true,
    "result": "pass",
    "evidence": "evidence reference/path/URL"
  },
  "space_activation_proof": {
    "recover_row_id": "runtime row id containing focused Recover Space proof",
    "dismiss_row_id": "runtime row id containing focused dismiss Space proof",
    "focused_recover_space_activation": true,
    "focused_dismiss_space_activation": true,
    "no_transport_inside_modal": true,
    "normal_transport_outside_modal": true,
    "result": "pass",
    "evidence": "evidence reference/path/URL"
  }
}

Scenario-specific fields:
- P1: logical client at least 1920x1080 before app zoom, zoom 100, 4+ offers,
  notice present, `full_interaction`, visible Recover/dismiss and all-row
  reachability. The required restore proof must bind this row.
- P2: primary-desktop-sized logical client at least 1920x1080, zoom 100, one
  long-title offer (`long_title: true`), no notice, `readable_controls`,
  `clear_dismiss_target`, visible Recover/dismiss and `focus_return`.
- C: logical client 1600x900, or a narrow documented window-chrome-adjusted
  equivalent, zoom 100, one offer, notice present, `essential_actions_visible`,
  `notice_visible`, visible Recover/dismiss.
- K: logical client 1280x720 or 1366x768, or a narrow documented
  window-chrome-adjusted equivalent, zoom 100, 4+ offers, no notice,
  `readable_controls`, at least one visible Recover, visible dismiss,
  `navigation_to_last_offer` and all-row reachability.
- E: logical client 1024x640 before app zoom, or a narrow documented
  window-chrome-adjusted equivalent, zoom 150, 4+ offers, notice present,
  actual layout approximately 683x427. Controls may start
  offscreen, but `recover_reachable`, `dismiss_reachable`,
  `reasonable_navigation_or_scrolling`, eventually visible/clickable
  Recover/dismiss, all-row reachability and a nonempty `navigation_method` are
  required. `recover_visible`/`dismiss_visible` in E mean fully visible and
  clickable after the recorded navigation/scroll, not necessarily initially.

Runtime row IDs must be unique. Keyboard, pointer, focus, scrolling,
session-only dismissal and no-background-activation evidence are required
somewhere across the matrix, not in every smoke row. For every row,
`result: "pass"` means no trap, crash, data loss or inaccessible essential
action. Entries explicitly classified as Tier-4/cosmetic-only do not block by
themselves; any other `blocking_defects` entry fails. Geometry regression may
use the actual `251cba2f` test `recovery_modal_fits_every_viewport_at_any_zoom`
or either legacy/implementation name shown above.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import sys

TOOL = "check_welcome_recovery_successor"
SCHEMA_VERSION = 3
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
REJECTED_7D8 = "7d8cb2f991aa178436334d2e64a0b902f4e5b7e7"
REJECTED_0419 = "0419f27bed343144aa083aaf69d6e5cfc160cbae"
REJECTED_0B60 = "0b602facfc7cc86e0bc7fb0724dc89d666761d3b"
REJECTED_REVISIONS = {REJECTED_7D8, REJECTED_0419, REJECTED_0B60}
REQUIRED_SCENARIOS = ("P1", "P2", "C", "K", "E")


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def load_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8")), None
    except (OSError, json.JSONDecodeError) as exc:
        return None, str(exc)


def positive_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and value > 0


def positive_int(value):
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def valid_identity(evidence):
    revision = evidence.get("candidate_revision", "")
    tree = evidence.get("candidate_tree", "")
    return (HEX40.fullmatch(revision) is not None and HEX40.fullmatch(tree) is not None
            and revision not in REJECTED_REVISIONS)


def valid_binary(evidence):
    binary = evidence.get("binary")
    return (isinstance(binary, dict) and positive_int(binary.get("bytes"))
            and HEX64.fullmatch(str(binary.get("sha256", ""))) is not None)


def geometry_coverage(evidence):
    tests = evidence.get("geometry_tests")
    if not isinstance(tests, list):
        return False
    required_counts = {0, 1, 2, 4, 8}
    required_scales = {1.0, 1.25, 1.5}
    for item in tests:
        if not isinstance(item, dict):
            continue
        counts = set(item.get("counts") or [])
        scales = set(float(x) for x in (item.get("scales") or []))
        notices = set(item.get("notice_states") or [])
        heights = set(item.get("compact_heights") or [])
        if (item.get("name") in {"recovery_card_never_crosses_bottom_strip", "recovery_card_never_crosses_the_strip_at_any_zoom", "recovery_modal_fits_every_viewport_at_any_zoom"}
                and item.get("status") == "passed" and item.get("exit_code") == 0
                and required_counts.issubset(counts) and required_scales.issubset(scales)
                and {False, True}.issubset(notices) and 640 in heights
                and item.get("dimension_scaling_covered") is True
                and item.get("reachability_asserted") is True):
            return True
    return False


def runtime_rows(evidence):
    rows = evidence.get("runtime_rows")
    return rows if isinstance(rows, list) else []


def base_row_problems(row):
    problems = []
    for field in ("physical_width", "physical_height", "logical_client_width", "logical_client_height"):
        if not positive_int(row.get(field)):
            problems.append(f"{field} missing/not positive integer")
    for field in ("os_dpi_percent", "zoom_percent", "layout_width", "layout_height"):
        if not positive_number(row.get(field)):
            problems.append(f"{field} missing/not positive number")
    if not positive_int(row.get("offers")):
        problems.append("offers missing/not positive integer")
    if not isinstance(row.get("notice"), bool):
        problems.append("notice missing/not boolean")
    if row.get("result") != "pass":
        problems.append("result is not pass")
    if row.get("no_overlap") is not True:
        problems.append("no_overlap is not true")
    defects = row.get("blocking_defects")
    if defects not in (None, []):
        if not isinstance(defects, list):
            problems.append("blocking_defects is not a list")
        else:
            def cosmetic_only(item):
                if not isinstance(item, dict) or item.get("blocks_release") is True:
                    return False
                tier = str(item.get("severity") or item.get("tier") or item.get("classification") or "").lower().replace(" ", "-")
                return tier in {"tier-4", "tier4", "cosmetic", "tier-4-cosmetic", "cosmetic-only"}
            if any(not cosmetic_only(item) for item in defects):
                problems.append("blocking_defects contains a non-cosmetic/release-blocking defect")
    if not row.get("capture"):
        problems.append("capture evidence missing")
    if not row.get("id"):
        problems.append("id missing")
    return problems


def expect(row, field, problems):
    if row.get(field) is not True:
        problems.append(f"{field} is not true")


def chrome_documented(row):
    return bool(row.get("window_chrome") or row.get("window_chrome_note"))


def client_matches_target(row, width, height, target_width, target_height):
    """Representative target client size, allowing documented window chrome.

    The contract names target window sizes, while evidence records logical
    client size. Accept exact dimensions or a narrow chrome reduction (up to
    32 logical pixels on either axis) only when the row explicitly documents
    the chrome conversion. This does not relax P1/P2 primary-desktop coverage.
    """
    if (width, height) == (target_width, target_height):
        return True
    return (chrome_documented(row) and isinstance(width, int) and isinstance(height, int)
            and target_width - 32 <= width <= target_width
            and target_height - 32 <= height <= target_height
            and (width < target_width or height < target_height))


def scenario_problems(row):
    scenario = row.get("scenario")
    problems = base_row_problems(row)
    width = row.get("logical_client_width")
    height = row.get("logical_client_height")
    zoom = row.get("zoom_percent")
    offers = row.get("offers")
    notice = row.get("notice")

    if scenario == "P1":
        if not (isinstance(width, int) and width >= 1920 and isinstance(height, int) and height >= 1080):
            problems.append("P1 logical client is smaller than 1920x1080")
        if zoom != 100 or not isinstance(offers, int) or offers < 4 or notice is not True:
            problems.append("P1 must use zoom 100, 4+ offers and notice")
        for field in ("full_interaction", "recover_visible", "dismiss_visible", "all_rows_reachable"):
            expect(row, field, problems)
    elif scenario == "P2":
        if not (isinstance(width, int) and width >= 1920 and isinstance(height, int) and height >= 1080):
            problems.append("P2 logical client is smaller than 1920x1080")
        if zoom != 100 or offers != 1 or notice is not False or row.get("long_title") is not True:
            problems.append("P2 must use zoom 100, one long-title offer and no notice")
        for field in ("readable_controls", "clear_dismiss_target", "focus_return",
                      "recover_visible", "dismiss_visible"):
            expect(row, field, problems)
    elif scenario == "C":
        if not client_matches_target(row, width, height, 1600, 900):
            problems.append("C logical client is not 1600x900 or documented chrome-adjusted equivalent")
        if zoom != 100 or offers != 1 or notice is not True:
            problems.append("C must use zoom 100, one offer and notice")
        for field in ("essential_actions_visible", "notice_visible", "recover_visible", "dismiss_visible"):
            expect(row, field, problems)
    elif scenario == "K":
        if not (client_matches_target(row, width, height, 1280, 720) or client_matches_target(row, width, height, 1366, 768)):
            problems.append("K logical client is not 1280x720/1366x768 or documented chrome-adjusted equivalent")
        if zoom != 100 or not isinstance(offers, int) or offers < 4 or notice is not False:
            problems.append("K must use zoom 100, 4+ offers and no notice")
        for field in ("readable_controls", "recover_visible", "dismiss_visible",
                      "navigation_to_last_offer", "all_rows_reachable"):
            expect(row, field, problems)
    elif scenario == "E":
        if not client_matches_target(row, width, height, 1024, 640):
            problems.append("E logical client is not 1024x640 before app zoom or documented chrome-adjusted equivalent")
        if zoom != 150 or not isinstance(offers, int) or offers < 4 or notice is not True:
            problems.append("E must use zoom 150, 4+ offers and notice")
        layout_width = row.get("layout_width")
        layout_height = row.get("layout_height")
        if not (positive_number(layout_width) and 675 <= layout_width <= 690
                and positive_number(layout_height) and 420 <= layout_height <= 435):
            problems.append("E actual layout is not approximately 683x427")
        for field in ("recover_reachable", "dismiss_reachable", "reasonable_navigation_or_scrolling",
                      "recover_visible", "dismiss_visible", "all_rows_reachable"):
            expect(row, field, problems)
        if not row.get("navigation_method"):
            problems.append("E navigation_method missing")
    else:
        problems.append("unknown scenario")
    return problems


def scenario_coverage(evidence):
    rows = [row for row in runtime_rows(evidence) if isinstance(row, dict)]
    problems = []
    ids = [row.get("id") for row in rows if row.get("id")]
    if len(ids) != len(set(ids)):
        problems.append("runtime row ids are not unique")
    selected = {}
    for scenario in REQUIRED_SCENARIOS:
        matches = [row for row in rows if row.get("scenario") == scenario]
        if len(matches) != 1:
            problems.append(f"expected exactly one {scenario} runtime row, found {len(matches)}")
            continue
        row = matches[0]
        selected[scenario] = row
        row_problems = scenario_problems(row)
        if row_problems:
            problems.append(f"{scenario}: " + "; ".join(row_problems[:5]))
    return not problems, problems, selected


INTERACTION_FIELDS = ("keyboard_tested", "pointer_tested", "focus_tested", "scrolling_tested",
                      "session_only_dismissal", "no_background_activation")


def interaction_coverage(evidence):
    rows = [row for row in runtime_rows(evidence) if isinstance(row, dict)]
    return all(any(row.get(field) is True for row in rows) for field in INTERACTION_FIELDS)


def valid_space_activation(evidence):
    proof = evidence.get("space_activation_proof")
    rows = {row.get("id") for row in runtime_rows(evidence) if isinstance(row, dict) and row.get("id")}
    if not isinstance(proof, dict):
        return False
    return (proof.get("recover_row_id") in rows and proof.get("dismiss_row_id") in rows
            and proof.get("focused_recover_space_activation") is True
            and proof.get("focused_dismiss_space_activation") is True
            and proof.get("no_transport_inside_modal") is True
            and proof.get("normal_transport_outside_modal") is True
            and proof.get("result") == "pass" and bool(proof.get("evidence")))


def valid_restore(evidence, selected):
    proof = evidence.get("restore_proof")
    p1 = selected.get("P1")
    if not isinstance(proof, dict) or not isinstance(p1, dict):
        return False
    return (proof.get("row_id") == p1.get("id") and proof.get("clicked_recover") is True
            and proof.get("restored_newest_autosave") is True
            and proof.get("correct_project_selected") is True
            and proof.get("original_unchanged") is True
            and proof.get("guarded_save_preserved") is True
            and proof.get("explicit_save_as_preserved") is True
            and proof.get("result") == "pass" and bool(proof.get("evidence")))


def check(evidence, expected_revision=None, expected_tree=None):
    checks = []
    ok = True
    if expected_revision or expected_tree:
        ok &= add(checks, "expected-candidate-pin",
                  evidence.get("candidate_revision") == expected_revision and evidence.get("candidate_tree") == expected_tree,
                  "evidence candidate revision/tree exactly match the externally pinned rehearsal source")
    ok &= add(checks, "candidate-identity", valid_identity(evidence),
              "exact full lowercase candidate revision/tree are present and are not rejected 7d8cb2f9/0419f27b/0b602fac")
    ok &= add(checks, "binary-identity", valid_binary(evidence),
              "exact development binary byte count and lowercase SHA-256 are present")
    ok &= add(checks, "geometry-regression-coverage", geometry_coverage(evidence),
              "bounded recovery geometry passes 0/1/2/4/8 offers, both notice states, dimension scaling, existing zooms and reachability assertions")
    matrix_ok, matrix_problems, selected = scenario_coverage(evidence)
    detail = "P1/P2 plus C/K/E amended C1 runtime rows pass with required interaction and reachability evidence"
    if matrix_problems:
        detail += "; gaps: " + "; ".join(matrix_problems[:4])
    ok &= add(checks, "amended-c1-runtime-matrix", matrix_ok, detail)
    ok &= add(checks, "interaction-coverage", interaction_coverage(evidence),
              "keyboard, pointer, focus, scrolling, session-only dismissal and background-inertness evidence are each present somewhere in the amended matrix, without requiring every interaction on every smoke row")
    ok &= add(checks, "focused-space-activation-isolation", valid_space_activation(evidence),
              "live focused Space activates Recover and dismiss, Space cannot leak to transport inside the modal, and normal transport still works outside recovery")
    ok &= add(checks, "recover-click-restore-proof", valid_restore(evidence, selected),
              "the P1 row clicks Recover and proves newest-autosave restoration, correct project selection, original unchanged, guarded Save and explicit Save As preserved")
    return checks, ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--expected-candidate-revision")
    parser.add_argument("--expected-candidate-tree")
    args = parser.parse_args()
    args.expected_candidate_revision = (args.expected_candidate_revision or "").lower() or None
    args.expected_candidate_tree = (args.expected_candidate_tree or "").lower() or None
    if bool(args.expected_candidate_revision) != bool(args.expected_candidate_tree):
        print("ERROR: --expected-candidate-revision and --expected-candidate-tree must be supplied together", file=sys.stderr)
        return 2
    for label, value in (("--expected-candidate-revision", args.expected_candidate_revision), ("--expected-candidate-tree", args.expected_candidate_tree)):
        if value and HEX40.fullmatch(value) is None:
            print(f"ERROR: {label} must be a full 40-character lowercase hexadecimal object ID", file=sys.stderr)
            return 2
    evidence, error = load_json(args.evidence)
    if error:
        print(f"ERROR: cannot load evidence JSON: {error}", file=sys.stderr)
        return 2
    checks, ok = check(evidence, args.expected_candidate_revision, args.expected_candidate_tree)
    report = {
        "schema_version": SCHEMA_VERSION,
        "tool": TOOL,
        "expected_candidate_revision": args.expected_candidate_revision,
        "expected_candidate_tree": args.expected_candidate_tree,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "candidate_revision": evidence.get("candidate_revision"),
        "candidate_tree": evidence.get("candidate_tree"),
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
    print(f"welcome-recovery-successor: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
