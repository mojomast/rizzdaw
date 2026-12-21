"""Focused fixtures for check_welcome_recovery_successor.py (Python 3.10+)."""

import copy
import importlib.util
from pathlib import Path
import sys

MODULE_PATH = Path(__file__).resolve().parent / "check_welcome_recovery_successor.py"
spec = importlib.util.spec_from_file_location("check_welcome_recovery_successor", MODULE_PATH)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def base_row(row_id, scenario, width, height, zoom, offers, notice, layout=None):
    row = {
        "id": row_id,
        "scenario": scenario,
        "physical_width": width,
        "physical_height": height,
        "os_dpi_percent": 100,
        "logical_client_width": width,
        "logical_client_height": height,
        "zoom_percent": zoom,
        "layout_width": layout[0] if layout else width,
        "layout_height": layout[1] if layout else height,
        "offers": offers,
        "notice": notice,
        "result": "pass",
        "no_overlap": True,
        "keyboard_tested": True,
        "pointer_tested": True,
        "focus_tested": True,
        "scrolling_tested": True,
        "session_only_dismissal": True,
        "no_background_activation": True,
        "capture": f"{row_id}-capture",
    }
    if scenario == "P1":
        row.update({
            "full_interaction": True,
            "recover_visible": True,
            "dismiss_visible": True,
            "all_rows_reachable": True,
        })
    elif scenario == "P2":
        row.update({
            "long_title": True,
            "readable_controls": True,
            "clear_dismiss_target": True,
            "focus_return": True,
            "recover_visible": True,
            "dismiss_visible": True,
        })
    elif scenario == "C":
        row.update({
            "essential_actions_visible": True,
            "notice_visible": True,
            "recover_visible": True,
            "dismiss_visible": True,
        })
    elif scenario == "K":
        row.update({
            "readable_controls": True,
            "recover_visible": True,
            "dismiss_visible": True,
            "navigation_to_last_offer": True,
            "all_rows_reachable": True,
        })
    elif scenario == "E":
        row.update({
            "recover_reachable": True,
            "dismiss_reachable": True,
            "reasonable_navigation_or_scrolling": True,
            "recover_visible": True,
            "dismiss_visible": True,
            "all_rows_reachable": True,
            "navigation_method": "wheel then Tab/Enter",
        })
    return row


def valid_evidence():
    rows = [
        base_row("p1", "P1", 1920, 1080, 100, 4, True),
        base_row("p2", "P2", 2560, 1440, 100, 1, False),
        base_row("c", "C", 1600, 900, 100, 1, True),
        base_row("k", "K", 1280, 720, 100, 4, False),
        base_row("e", "E", 1024, 640, 150, 4, True, layout=(683, 427)),
    ]
    return {
        "candidate_revision": "1" * 40,
        "candidate_tree": "2" * 40,
        "binary": {"bytes": 63128576, "sha256": "a" * 64},
        "geometry_tests": [{
            "name": "recovery_card_never_crosses_bottom_strip",
            "status": "passed",
            "command": "cargo test recovery_card_never_crosses_bottom_strip",
            "exit_code": 0,
            "counts": [0, 1, 2, 4, 8],
            "notice_states": [False, True],
            "scales": [1.0, 1.25, 1.5],
            "compact_heights": [640],
            "dimension_scaling_covered": True,
            "reachability_asserted": True,
        }],
        "runtime_rows": rows,
        "restore_proof": {
            "row_id": "p1",
            "clicked_recover": True,
            "restored_newest_autosave": True,
            "correct_project_selected": True,
            "original_unchanged": True,
            "guarded_save_preserved": True,
            "explicit_save_as_preserved": True,
            "result": "pass",
            "evidence": "restore-reference",
        },
        "space_activation_proof": {
            "recover_row_id": "p1",
            "dismiss_row_id": "p1",
            "focused_recover_space_activation": True,
            "focused_dismiss_space_activation": True,
            "no_transport_inside_modal": True,
            "normal_transport_outside_modal": True,
            "result": "pass",
            "evidence": "space-reference",
        },
    }


def check(evidence):
    return module.check(evidence)[1]


def row(evidence, scenario):
    return next(item for item in evidence["runtime_rows"] if item["scenario"] == scenario)


def expect(name, condition):
    if not condition:
        raise AssertionError(name)
    print(f"PASS {name}")


def main():
    valid = valid_evidence()
    expect("valid-amended-c1-evidence-accepted", check(valid))

    rejected = copy.deepcopy(valid)
    rejected["candidate_revision"] = module.REJECTED_7D8
    expect("rejected-7d8-revision-fails", not check(rejected))

    rejected0419 = copy.deepcopy(valid)
    rejected0419["candidate_revision"] = module.REJECTED_0419
    expect("rejected-0419-revision-fails", not check(rejected0419))

    rejected0b60 = copy.deepcopy(valid)
    rejected0b60["candidate_revision"] = module.REJECTED_0B60
    expect("rejected-0b602fac-revision-fails", not check(rejected0b60))

    missing_e = copy.deepcopy(valid)
    missing_e["runtime_rows"] = [item for item in missing_e["runtime_rows"] if item["scenario"] != "E"]
    expect("missing-e-scenario-fails", not check(missing_e))

    duplicate_e = copy.deepcopy(valid)
    duplicate_e["runtime_rows"].append(copy.deepcopy(row(duplicate_e, "E")))
    expect("duplicate-e-scenario-fails", not check(duplicate_e))

    e_unreachable = copy.deepcopy(valid)
    row(e_unreachable, "E")["recover_reachable"] = False
    expect("e-unreachable-recover-fails", not check(e_unreachable))

    e_no_method = copy.deepcopy(valid)
    row(e_no_method, "E")["navigation_method"] = ""
    expect("e-missing-navigation-method-fails", not check(e_no_method))

    e_wrong_layout = copy.deepcopy(valid)
    row(e_wrong_layout, "E")["layout_width"] = 1024
    expect("e-unscaled-layout-fails", not check(e_wrong_layout))

    p1_incomplete = copy.deepcopy(valid)
    row(p1_incomplete, "P1")["full_interaction"] = False
    expect("p1-missing-full-interaction-fails", not check(p1_incomplete))

    p2_focus = copy.deepcopy(valid)
    row(p2_focus, "P2")["focus_return"] = False
    expect("p2-missing-focus-return-fails", not check(p2_focus))

    c_wrong_size = copy.deepcopy(valid)
    row(c_wrong_size, "C")["logical_client_width"] = 1599
    expect("c-wrong-logical-size-fails", not check(c_wrong_size))

    k_no_navigation = copy.deepcopy(valid)
    row(k_no_navigation, "K")["navigation_to_last_offer"] = False
    expect("k-missing-last-offer-navigation-fails", not check(k_no_navigation))

    no_restore = copy.deepcopy(valid)
    no_restore["restore_proof"]["clicked_recover"] = False
    expect("missing-recover-click-fails", not check(no_restore))

    wrong_restore_row = copy.deepcopy(valid)
    wrong_restore_row["restore_proof"]["row_id"] = "e"
    expect("restore-not-bound-to-p1-fails", not check(wrong_restore_row))

    wrong_project = copy.deepcopy(valid)
    wrong_project["restore_proof"]["correct_project_selected"] = False
    expect("wrong-project-restore-fails", not check(wrong_project))

    save_regression = copy.deepcopy(valid)
    save_regression["restore_proof"]["guarded_save_preserved"] = False
    expect("guarded-save-regression-fails", not check(save_regression))

    overlap = copy.deepcopy(valid)
    row(overlap, "P1")["no_overlap"] = False
    expect("overlap-row-fails", not check(overlap))

    blocking = copy.deepcopy(valid)
    row(blocking, "K")["blocking_defects"] = ["trap"]
    expect("blocking-defect-fails", not check(blocking))

    missing_metadata = copy.deepcopy(valid)
    del row(missing_metadata, "C")["os_dpi_percent"]
    expect("missing-os-dpi-metadata-fails", not check(missing_metadata))

    missing_geometry = copy.deepcopy(valid)
    missing_geometry["geometry_tests"][0]["counts"] = [1, 4]
    expect("incomplete-geometry-counts-fail", not check(missing_geometry))

    missing_dimension_scaling = copy.deepcopy(valid)
    missing_dimension_scaling["geometry_tests"][0]["dimension_scaling_covered"] = False
    expect("missing-dimension-scaling-fails", not check(missing_dimension_scaling))

    alternate_name = copy.deepcopy(valid)
    alternate_name["geometry_tests"][0]["name"] = "recovery_card_never_crosses_the_strip_at_any_zoom"
    expect("implementor-geometry-test-name-accepted", check(alternate_name))

    actual_name = copy.deepcopy(valid)
    actual_name["geometry_tests"][0]["name"] = "recovery_modal_fits_every_viewport_at_any_zoom"
    expect("actual-251cba2f-geometry-test-name-accepted", check(actual_name))

    unique_ids = copy.deepcopy(valid)
    row(unique_ids, "K")["id"] = "p1"
    expect("duplicate-runtime-row-id-fails", not check(unique_ids))

    smoke_sparse = copy.deepcopy(valid)
    for scenario in ("C", "K", "E"):
        target = row(smoke_sparse, scenario)
        for field in ("keyboard_tested", "pointer_tested", "focus_tested", "scrolling_tested",
                      "session_only_dismissal", "no_background_activation"):
            target[field] = False
    expect("interactions-not-required-on-every-smoke-row", check(smoke_sparse))

    missing_interaction = copy.deepcopy(smoke_sparse)
    row(missing_interaction, "P1")["scrolling_tested"] = False
    row(missing_interaction, "P2")["scrolling_tested"] = False
    expect("missing-matrix-wide-scrolling-coverage-fails", not check(missing_interaction))

    chrome_c = copy.deepcopy(valid)
    row(chrome_c, "C")["physical_width"] = 1600
    row(chrome_c, "C")["logical_client_width"] = 1584
    row(chrome_c, "C")["window_chrome"] = "1600x900 target window; 16 logical horizontal pixels consumed by window chrome"
    expect("documented-c-window-chrome-accepted", check(chrome_c))

    undocumented_chrome = copy.deepcopy(valid)
    row(undocumented_chrome, "C")["logical_client_width"] = 1584
    expect("undocumented-c-window-chrome-fails", not check(undocumented_chrome))

    missing_space = copy.deepcopy(valid)
    del missing_space["space_activation_proof"]
    expect("missing-focused-space-proof-fails", not check(missing_space))

    transport_leak = copy.deepcopy(valid)
    transport_leak["space_activation_proof"]["no_transport_inside_modal"] = False
    expect("transport-leak-inside-modal-fails", not check(transport_leak))

    outside_transport = copy.deepcopy(valid)
    outside_transport["space_activation_proof"]["normal_transport_outside_modal"] = False
    expect("missing-outside-transport-isolation-fails", not check(outside_transport))

    cosmetic = copy.deepcopy(valid)
    row(cosmetic, "K")["blocking_defects"] = [{"severity": "tier-4-cosmetic", "summary": "minor cosmetic artifact"}]
    expect("tier4-cosmetic-alone-not-blocking", check(cosmetic))

    height_chrome = copy.deepcopy(valid)
    row(height_chrome, "C")["physical_height"] = 900
    row(height_chrome, "C")["logical_client_height"] = 884
    row(height_chrome, "C")["window_chrome"] = "1600x900 target window; 16 logical vertical pixels consumed by window chrome"
    expect("documented-height-only-window-chrome-accepted", check(height_chrome))

    expect("matching-external-candidate-pin-accepted", module.check(valid, "1" * 40, "2" * 40)[1])
    expect("wrong-external-candidate-pin-fails", not module.check(valid, "9f9324762e6829f1980351984f2113e10406210c", "7bbc68318901416a1581893fe31e404a68598443")[1])

    print("welcome-recovery-successor fixtures: 36 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
