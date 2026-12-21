"""Fixture tests for check_composition_manifest.py (Python 3.10+)."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "check_composition_manifest.py"
ZERO40 = "0" * 40
ONE40 = "1" * 40
SHA = "a" * 64
OVERLAY40 = "a" * 40


def valid_manifest():
    inputs = []
    for ident in ("rc3-base", "rc4-notices", "usability-input", "audio-default", "template-location", "ui-zoom"):
        revision, tree = {
            "rc3-base": ("ade891149c697030cdfde09803f814e01df3aea9", "0791f229611c7080d7b42bb38e301d26bf5cb711"),
            "rc4-notices": ("5d9d135c8208e25f34d82620c402f4c2a929adff", "089fcb7ad8bb5225a3ac34dfc68b35344a802374"),
            "usability-input": ("1111111111111111111111111111111111111111", "2222222222222222222222222222222222222222"),
            "audio-default": ("443e20fd214403cba4f31fed530755ca6edb4dae", "5a85b7e813952aab7c45c6b9e011b80bb1857eef"),
            "template-location": ("dbef78e2648715077db70e86d5e25525b2e9f67b", "de43f42588433b22e4ded63c35d5483a8f420d6e"),
            "ui-zoom": ("cd13478def4e20f13527809556d20b49c7e7984e", "bdbd2bea4c418d1d24c8b4c1282fbf6e8bcd3903"),
        }[ident]
        inputs.append({
            "id": ident,
            "role": ident,
            "revision": revision,
            "tree": tree,
            "include_decision": "included",
            "evidence": "integrator composition evidence",
            "inclusion_mode": "exact-path-delta",
            "inclusion_evidence": "integrator inclusion evidence",
            "changed_paths": ["apps/rizzdaw/src/main.rs"],
            "path_delta_evidence": "exact path/delta comparison evidence",
            "required_tests": ["open_adopts_save_target_and_saves_in_place"] if ident == "template-location" else [],
            "path_effects": ([{"path": "scripts/package.ps1", "evidence": "exact README reproducibility comparison"},
                              {"path": "scripts/package-readme.md", "evidence": "exact README reproducibility comparison"}]
                             if ident == "rc4-notices" else []),
            "acceptance_evidence": ({
                "checkpoint_ordering": "independent two-pass newest-first verification",
                "recovery_selection": "independent intended-project selection verification",
                "real_restore": "real autosave edited-content restore verification",
                "layout_nonoverlap": "standard and scaled capture nonoverlap evidence",
                "invalid_torn_stale_controls": "malformed/torn/wrong-project/future-generation/alias/equal-source/stale control evidence",
                "guarded_save_continuity": "guarded post-recovery save and recents persistence evidence",
                "worker_correctness": "nonblocking scan, stale-result isolation and refresh evidence",
                "focused_regression": "focused usability regression evidence",
            } if ident == "usability-input" else {}),
        })
    return {
        "schema_version": 1,
        "release": {"version": "0.9.1", "candidate_revision": ZERO40, "candidate_tree": ONE40, "variant": "release", "publication_hold": True},
        "inputs": inputs,
        "composition": {
            "integration_order": ["rc3-base", "rc4-notices", "usability-input", "audio-default", "template-location", "ui-zoom"],
            "integration_events": [
                {"input_id": "template-location", "revision": "4444444444444444444444444444444444444444", "action": "initial cherry-pick of f575e12f", "evidence": "probe declaration"},
                {"input_id": "template-location", "revision": "5555555555555555555555555555555555555555", "action": "in-place-save test restoration cherry-pick", "evidence": "probe declaration"},
                {"input_id": "template-location", "revision": "6666666666666666666666666666666666666666", "action": "restored regression-test input cherry-pick", "evidence": "probe declaration"},
                {"input_id": "template-location", "revision": "7777777777777777777777777777777777777777", "action": "corrected input tip cherry-pick", "evidence": "probe declaration"},
            ],
            "lockfiles_changed": False,
            "dependency_manifests_changed": False,
            "product_code_changed": True,
            "conflict_resolutions": [{"path": "experimental/rune/src/studio/welcome.rs", "resolution": "manual union retaining R4 recovery helpers and template wrap_notice", "evidence": "integrator exact conflict review"}],
            "extra_files": [],
            "overlay_witness": {
                "checker": "docs/handoff/check_091_overlay.py",
                "checker_revision": "c7baa239fa360b807dc373ed06c2337f4d397d56",
                "profile": "r4-inputs",
                "command": f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs",
                "passed": True,
                "evidence": "exact overlay witness output/log reference",
            },
        },
        "artifact": {
            "filename": "rizzdaw-0.9.1-rc4-final.zip",
            "bytes": 1,
            "sha256": SHA,
            "payload_source_revision": ZERO40,
            "producer": {"script": "scripts/zip_package.py", "revision": ZERO40, "command": "python scripts/zip_package.py payload out.zip", "raw_member_names": "posix-forward-slash"},
            "deterministic_repack": {"performed": True, "sha256": SHA, "evidence": "independent repack evidence"},
        },
        "evidence_reuse": [
            {"id": "rc4-notices-payload", "evidence": "prior", "disposition": "reused-bit-identical", "comparison": "517/517 payload equality", "reason": "unchanged payload"},
            {"id": "posix-archive-producer", "evidence": "prior", "disposition": "regenerated", "reason": "new final artifact"},
            {"id": "dependency-inventory", "evidence": "prior", "disposition": "reused", "reason": "locks unchanged"},
            {"id": "rune-git-source-review", "evidence": "prior", "disposition": "reused", "reason": "graph unchanged"},
            {"id": "rc3-compatibility-rollback", "evidence": "prior", "disposition": "invalidated", "reason": "final artifact differs"},
        ],
        "rollback": {"compatibility_evidence": "pending final verifier", "upgrade_rollback_evidence": "pending final verifier", "scope": "0.9.0 CLI project compatibility"},
        "missing_evidence": [{"id": "final-interactive", "owner": "Windows integrator", "acceptance_criteria": "documented final hardware/GUI pass"}],
    }


def run(manifest, tmp, name, extra_args=()):
    src = tmp / f"{name}.json"
    out = tmp / f"{name}-result.json"
    src.write_text(json.dumps(manifest), encoding="utf-8")
    result = subprocess.run([sys.executable, "-B", str(SCRIPT), str(src), "--json", str(out), *extra_args], capture_output=True, text=True)
    report = json.loads(out.read_text(encoding="utf-8")) if out.exists() else {}
    return result, report


def expect(name, condition, detail):
    if not condition:
        raise AssertionError(f"{name}: {detail}")
    print(f"PASS {name}")


def main():
    tmp = Path(tempfile.mkdtemp(prefix="composition-manifest-fixtures-"))
    try:
        result, report = run(valid_manifest(), tmp, "valid")
        expect("valid-composition", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"] = [row for row in invalid["inputs"] if row["id"] != "ui-zoom"]
        result, report = run(invalid, tmp, "missing-input")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-input-accounting", result.returncode == 1 and "expected-inputs-accounted" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["lockfiles_changed"] = True
        result, report = run(invalid, tmp, "dependency-stale")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("dependency-reuse-consistency", result.returncode == 1 and "dependency-evidence-consistency" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["integration_order"].remove("audio-default")
        result, report = run(invalid, tmp, "order-contradiction")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("integration-order-contradiction", result.returncode == 1 and "integration-order" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["evidence_reuse"][0]["disposition"] = "reused"
        result, report = run(invalid, tmp, "plain-reuse")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("plain-payload-reuse-rejected", result.returncode == 1 and "payload-producer-reuse-comparison" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][3]["include_decision"] = "excluded"
        result, report = run(invalid, tmp, "audio-excluded")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("required-audio-input-included", result.returncode == 1 and "input-decisions-valid" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        del invalid["inputs"][3]["path_delta_evidence"]
        result, report = run(invalid, tmp, "missing-path-delta")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("nonancestor-requires-path-delta-evidence", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "f575e12fe06ee34df38252339dd1d4b58cb2d3eb"
        result, report = run(invalid, tmp, "old-template-pin")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("old-template-pin-rejected", result.returncode == 1 and "input-pins-match-verified-evidence" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["required_tests"] = []
        result, report = run(invalid, tmp, "missing-template-test")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("template-test-name-required", result.returncode == 1 and "template-in-place-save-test-gate" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["integration_events"] = []
        result, report = run(invalid, tmp, "missing-integration-events")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("integration-events-required", result.returncode == 1 and "integration-events-ancestry-distinct" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["integration_events"] = [
            {"input_id": "audio-default", "revision": "8888888888888888888888888888888888888888", "action": "audio correction cherry-pick", "evidence": "integrator evidence"}
        ]
        result, report = run(invalid, tmp, "missing-template-integration-event")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("template-integration-event-required", result.returncode == 1 and "integration-events-ancestry-distinct" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][1]["path_effects"] = []
        result, report = run(invalid, tmp, "missing-notice-path-effects")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("notice-path-effects-required", result.returncode == 1 and "rc4-notices-path-effects" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][3]["path_delta_evidence"] = "<exact per-path delta comparison>"
        result, report = run(invalid, tmp, "placeholder-path-delta")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("placeholder-path-delta-rejected", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["required_tests"] = None
        invalid["inputs"][1]["path_effects"] = None
        result, report = run(invalid, tmp, "null-list-fields")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("null-list-fields-report", result.returncode == 1 and "input-row-shape" in failed and report.get("checks"), result.stdout + result.stderr)

        valid = valid_manifest()
        valid["inputs"][3]["path_delta_evidence"] = "<https://example.invalid/path-delta-evidence>"
        result, report = run(valid, tmp, "autolink-evidence")
        expect("markdown-autolink-evidence-accepted", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["integration_events"][0]["evidence"] = "<probe/integration evidence>"
        result, report = run(invalid, tmp, "placeholder-integration-event")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("placeholder-integration-event-rejected", result.returncode == 1 and "integration-events-ancestry-distinct" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][3]["path_delta_evidence"] = "filled later from <exact per-path delta comparison>"
        result, report = run(invalid, tmp, "embedded-placeholder")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("embedded-placeholder-rejected", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][3]["path_delta_evidence"] = "<https://>"
        result, report = run(invalid, tmp, "incomplete-autolink")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("incomplete-autolink-rejected", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        valid = valid_manifest()
        valid["inputs"][3]["path_delta_evidence"] = "checkpoint filename pattern .rune_<id>.rizz verified in recovery evidence"
        result, report = run(valid, tmp, "rune-id-pattern-evidence")
        expect("rune-id-pattern-evidence-accepted", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][2]["acceptance_evidence"].pop("layout_nonoverlap")
        result, report = run(invalid, tmp, "missing-layout-evidence")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-layout-evidence-rejected", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][2]["acceptance_evidence"].pop("worker_correctness")
        result, report = run(invalid, tmp, "missing-worker-evidence")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-worker-evidence-rejected", result.returncode == 1 and "input-row-shape" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"].pop("overlay_witness")
        result, report = run(invalid, tmp, "missing-overlay")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-overlay-witness-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["overlay_witness"]["profile"] = "r3-inputs"
        invalid["composition"]["overlay_witness"]["passed"] = False
        result, report = run(invalid, tmp, "wrong-overlay-profile")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("wrong-overlay-profile-or-failure-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["composition"]["overlay_witness"]["command"] = "python3 -B docs/handoff/check_091_overlay.py 9999999999999999999999999999999999999999 8888888888888888888888888888888888888888 --r4-inputs"
        result, report = run(invalid, tmp, "wrong-overlay-target")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("wrong-overlay-candidate-target-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][2].pop("include_decision")
        result, report = run(invalid, tmp, "missing-input-decision")
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-input-decision-rejected", result.returncode == 1 and "input-decisions-valid" in failed and "integration-order" in failed, result.stdout + result.stderr)

        valid = valid_manifest()
        result, report = run(valid, tmp, "stale-template-pin", ["--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444"])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("stale-template-pin-rejected", result.returncode == 1 and "input-pins-match-verified-evidence" in failed, result.stdout + result.stderr)

        valid = valid_manifest()
        valid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        valid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        valid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        valid["composition"]["overlay_witness"]["command"] = (
            f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
            "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444"
        )
        result, report = run(valid, tmp, "accepted-template-successor", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-overlay-checker-revision", OVERLAY40,
        ])
        expect("accepted-template-successor-pin-and-overlay-allowed", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = json.loads(json.dumps(valid))
        invalid["composition"]["overlay_witness"]["checker_revision"] = "23ca8cd44ab9edddb1097e459dcffd70b8cd0532"
        result, report = run(invalid, tmp, "stale-23ca-overlay-with-successor", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-overlay-checker-revision", "23ca8cd44ab9edddb1097e459dcffd70b8cd0532",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("stale-23ca-overlay-rejected-for-successor", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        invalid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        result, report = run(invalid, tmp, "wrong-template-successor-tree", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "5555555555555555555555555555555555555555",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("wrong-template-successor-tree-rejected", result.returncode == 1 and "input-pins-match-verified-evidence" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        invalid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        result, report = run(invalid, tmp, "historical-overlay-with-successor", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("historical-overlay-rejected-for-successor", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        invalid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        invalid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        result, report = run(invalid, tmp, "missing-location-successor-overlay-args", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-location-successor-overlay-args-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)


        valid = valid_manifest()
        valid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        valid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        device_row = dict(valid["inputs"][3])
        device_row.update({
            "id": "device-memory",
            "role": "device-memory successor",
            "revision": "8c81d2f61dd578a7e347b38b52664d3bb24aef40",
            "tree": "41f681394f801e9611ebe3bd5e0b8f47f876b5d1",
        })
        valid["inputs"].append(device_row)
        valid["composition"]["integration_order"].append("device-memory")
        valid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        valid["composition"]["overlay_witness"]["command"] = (
            f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
            "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444 "
            "--device-memory 8c81d2f61dd578a7e347b38b52664d3bb24aef40 41f681394f801e9611ebe3bd5e0b8f47f876b5d1"
        )
        valid["composition"]["conflict_resolutions"].extend([
            {"path": "experimental/rune/src/studio/session.rs", "resolution": "manual union of audio-memory and template-location regression test blocks", "evidence": "integrator exact conflict review"},
            {"path": "experimental/rune/src/studio/settings.rs", "resolution": "single merged test module retaining audio-memory and zoom tests", "evidence": "integrator exact conflict review"},
        ])
        result, report = run(valid, tmp, "accepted-device-memory", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-device-memory-input", "8c81d2f61dd578a7e347b38b52664d3bb24aef40",
            "--expected-device-memory-tree", "41f681394f801e9611ebe3bd5e0b8f47f876b5d1",
            "--expected-overlay-checker-revision", OVERLAY40,
        ])
        expect("accepted-device-memory-pin-and-overlay-allowed", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        invalid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        invalid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        invalid["composition"]["overlay_witness"]["command"] = (
            f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
            "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444"
        )
        result, report = run(invalid, tmp, "missing-device-memory-row", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-device-memory-input", "8c81d2f61dd578a7e347b38b52664d3bb24aef40",
            "--expected-device-memory-tree", "41f681394f801e9611ebe3bd5e0b8f47f876b5d1",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-device-memory-row-rejected", result.returncode == 1 and "expected-inputs-accounted" in failed, result.stdout + result.stderr)


        valid = valid_manifest()
        valid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        valid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        menu_row = dict(valid["inputs"][5])
        menu_row.update({
            "id": "menu-hint-align",
            "role": "menu-hint successor",
            "revision": "4c64746d148d4c53938509aa19226f5394ba756c",
            "tree": "e442fe27362400b12a24d6fe49dea1a48f9453a9",
        })
        valid["inputs"].append(menu_row)
        valid["composition"]["integration_order"].append("menu-hint-align")
        valid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        valid["composition"]["overlay_witness"]["command"] = (
            f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
            "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444 "
            "--menu-hints 4c64746d148d4c53938509aa19226f5394ba756c e442fe27362400b12a24d6fe49dea1a48f9453a9"
        )
        result, report = run(valid, tmp, "accepted-menu-hint", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-menu-hint-input", "4c64746d148d4c53938509aa19226f5394ba756c",
            "--expected-menu-hint-tree", "e442fe27362400b12a24d6fe49dea1a48f9453a9",
            "--expected-overlay-checker-revision", OVERLAY40,
        ])
        expect("accepted-menu-hint-pin-allowed", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)


        invalid = valid_manifest()
        invalid["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
        invalid["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
        invalid["composition"]["overlay_witness"]["checker_revision"] = OVERLAY40
        invalid["composition"]["overlay_witness"]["command"] = (
            f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
            "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444"
        )
        invalid["composition"]["conflict_resolutions"] = []
        result, report = run(invalid, tmp, "missing-welcome-conflict", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-welcome-conflict-rejected", result.returncode == 1 and "welcome-manual-conflict-resolution" in failed, result.stdout + result.stderr)


        valid = valid_manifest()
        result, report = run(valid, tmp, "missing-audio-conflicts", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-device-memory-input", "5555555555555555555555555555555555555555",
            "--expected-device-memory-tree", "6666666666666666666666666666666666666666",
        ])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-audio-conflicts-rejected", result.returncode == 1 and "audio-manual-conflict-resolutions" in failed, result.stdout + result.stderr)

        A2FF = "a2ff112f7c7046b1724127734b4ec2ac06cb5518"
        WELCOME_REV = "c" * 40
        WELCOME_TREE = "d" * 40
        WELCOME_BLOB = "e" * 40

        def welcome_bound_manifest():
            manifest = valid_manifest()
            manifest["inputs"][4]["revision"] = "3333333333333333333333333333333333333333"
            manifest["inputs"][4]["tree"] = "4444444444444444444444444444444444444444"
            overlay = manifest["composition"]["overlay_witness"]
            overlay["checker_revision"] = A2FF
            overlay["welcome_successor_revision"] = WELCOME_REV
            overlay["welcome_successor_tree"] = WELCOME_TREE
            overlay["welcome_successor_blob"] = WELCOME_BLOB
            overlay["command"] = (
                f"python3 -B docs/handoff/check_091_overlay.py {ZERO40} {ONE40} --r4-inputs "
                "--location-successor 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444 "
                f"--welcome-successor {WELCOME_REV} {WELCOME_TREE} {WELCOME_BLOB}"
            )
            return manifest

        welcome_args = [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-overlay-checker-revision", A2FF,
            "--expected-welcome-successor-revision", WELCOME_REV,
            "--expected-welcome-successor-tree", WELCOME_TREE,
            "--expected-welcome-successor-blob", WELCOME_BLOB,
        ]
        result, report = run(welcome_bound_manifest(), tmp, "accepted-welcome-successor-binding", welcome_args)
        expect("accepted-welcome-successor-pin-and-command-allowed", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        invalid = welcome_bound_manifest()
        invalid["composition"]["overlay_witness"]["command"] = invalid["composition"]["overlay_witness"]["command"].split(" --welcome-successor", 1)[0]
        result, report = run(invalid, tmp, "missing-welcome-successor-command", welcome_args)
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-welcome-successor-command-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = welcome_bound_manifest()
        invalid["composition"]["overlay_witness"]["welcome_successor_blob"] = "f" * 40
        result, report = run(invalid, tmp, "wrong-welcome-successor-blob", welcome_args)
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("wrong-welcome-successor-blob-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        invalid = welcome_bound_manifest()
        del invalid["composition"]["overlay_witness"]["welcome_successor_revision"]
        result, report = run(invalid, tmp, "missing-welcome-successor-fields", welcome_args)
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("missing-welcome-successor-fields-rejected", result.returncode == 1 and "overlay-witness" in failed, result.stdout + result.stderr)

        GUARD_OVERLAY = "69f2387435b2b0c764256d812196d655132ec087"
        guard_manifest = welcome_bound_manifest()
        guard_manifest["composition"]["overlay_witness"]["checker_revision"] = GUARD_OVERLAY
        guard_args = [*welcome_args[0:4], "--expected-overlay-checker-revision", GUARD_OVERLAY, *welcome_args[6:]]
        result, report = run(guard_manifest, tmp, "accepted-guard-overlay-binding", guard_args)
        expect("accepted-69f23874-pin-and-command-allowed", result.returncode == 0 and report.get("ok"), result.stdout + result.stderr)

        result, report = run(guard_manifest, tmp, "missing-guard-welcome-pins", [
            "--expected-template-location-input", "3333333333333333333333333333333333333333",
            "--expected-template-location-tree", "4444444444444444444444444444444444444444",
            "--expected-overlay-checker-revision", GUARD_OVERLAY,
        ])
        expect("missing-69f23874-welcome-pins-rejected", result.returncode == 2, result.stdout + result.stderr)

        valid = valid_manifest()
        result, report = run(valid, tmp, "stale-usability-pin", ["--expected-usability-input", "3333333333333333333333333333333333333333"])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("stale-usability-pin-rejected", result.returncode == 1 and "input-pins-match-verified-evidence" in failed, result.stdout + result.stderr)

        valid = valid_manifest()
        result, report = run(valid, tmp, "substituted-artifact-sha", ["--expect-artifact-sha256", "b" * 64])
        failed = {row["code"] for row in report.get("checks", []) if row["status"] == "failed"}
        expect("substituted-artifact-sha-rejected", result.returncode == 1 and "artifact-sha256-match" in failed, result.stdout + result.stderr)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("composition-manifest fixtures: 44 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
