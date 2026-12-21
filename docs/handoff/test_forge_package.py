"""Focused synthetic fixtures for check_forge_package.py (Python 3.10+)."""

import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

MODULE_PATH = Path(__file__).resolve().parent / "check_forge_package.py"
spec = importlib.util.spec_from_file_location("check_forge_package", MODULE_PATH)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
REV = "1" * 40


def sha(data):
    return hashlib.sha256(data).hexdigest()


def moduleinfo_document():
    return {
        "Name": "Forge",
        "Version": "0.1.0",
        "Factory Info": {
            "Vendor": "RizzDAW",
            "URL": "https://github.com/mojomast/rizzdaw",
            "E-Mail": "",
            "Flags": {"Unicode": True, "Classes Discardable": False, "Component Non Discardable": False},
        },
        "Classes": [{
            "CID": module.CLASS_ID.upper(),
            "Category": "Audio Module Class",
            "Name": "Forge",
            "Vendor": "RizzDAW",
            "Version": "0.1.0",
            "SDKVersion": "VST 3.8.0",
            "Sub Categories": ["Instrument", "Synth"],
            "Class Flags": 0,
            "Cardinality": 2147483647,
            "Snapshots": [],
        }],
    }


def expect(name, condition):
    if not condition:
        raise AssertionError(name)
    print(f"PASS {name}")


def status(checks, code):
    return next(row["status"] for row in checks if row["code"] == code)


def make_zip(path, mutate=None):
    module_bytes = b"synthetic module payload"
    bundle = "Contents/x86_64-linux/Forge.so"
    architecture = "x86_64"
    if mutate == "wrong-platform-row":
        bundle = "Contents/x86_64-win/Forge.vst3"
    if mutate == "invalid-architecture-type":
        architecture = ["x86_64"]
    manifest = {
        "source_commit": REV,
        "vst3_class_id": module.CLASS_ID,
        "modules": {"linux": {
            "architecture": architecture,
            "bundle_path": bundle,
            "sha256": sha(module_bytes),
            "bytes": len(module_bytes),
        }},
        "validation": {"status": "not_supplied"},
    }
    if mutate == "legacy-v2":
        manifest["format_version"] = 2
    moduleinfo_payload = None
    if mutate in {"valid-v2", "missing-moduleinfo-member", "moduleinfo-hash-mismatch", "moduleinfo-schema-mismatch"}:
        document = moduleinfo_document()
        if mutate == "moduleinfo-schema-mismatch":
            document["Factory Info"]["Vendor"] = "Wrong Vendor"
        moduleinfo_payload = (json.dumps(document, indent=2) + "\n").encode()
        manifest["format_version"] = 2
        manifest["module_info"] = {
            "file": module.MODULEINFO_ARCHIVE_PATH,
            "sha256": "0" * 64 if mutate == "moduleinfo-hash-mismatch" else sha(moduleinfo_payload),
        }
    notices = "\n".join(f"- `{name} 1.0`" for name in ("blake3", "rustfft", "serde_json", "forge-vst3", "vst3"))
    if mutate == "missing-exact-vst3-notice":
        notices = notices.replace("- `vst3 1.0`\n", "").replace("- `vst3 1.0`", "")
    rows = {
        "manifest.json": json.dumps(manifest).encode(),
        "THIRD_PARTY_LICENSES.md": notices.encode(),
        "LICENSE-APACHE": b"apache",
        "LICENSE-MIT": b"mit",
        "README.txt": b"readme",
        "Forge.vst3/Contents/x86_64-linux/Forge.so": module_bytes,
    }
    if moduleinfo_payload is not None and mutate != "missing-moduleinfo-member":
        rows[module.MODULEINFO_ARCHIVE_PATH] = moduleinfo_payload
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_STORED) as archive:
        for name, payload in rows.items():
            archive.writestr(name, payload)


def validate_zip(path):
    checks = []
    module.validate_zip(path, REV, checks)
    return checks


def make_matrix(root):
    positive = []
    pairs = []
    for index in range(176):
        exact_file = f"states/presets/exact/{index:03d}.json"
        legacy_file = f"states/presets/legacy/{index:03d}.json"
        exact_payload = json.dumps({"index": index, "exact": True}).encode()
        legacy_payload = json.dumps({"index": index, "legacy": True}).encode()
        for rel, payload in ((exact_file, exact_payload), (legacy_file, legacy_payload)):
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(payload)
        params = f"{index:064x}"[-64:]
        patch = f"{index + 176:064x}"[-64:]
        exact_id = f"exact-{index}"
        legacy_id = f"legacy-{index}"
        positive.extend([
            {"id": exact_id, "file": exact_file, "bytes": len(exact_payload), "sha256": sha(exact_payload), "params_sha256": params, "patch_sha256": patch},
            {"id": legacy_id, "file": legacy_file, "bytes": len(legacy_payload), "sha256": sha(legacy_payload), "params_sha256": params, "patch_sha256": patch},
        ])
        pairs.append({"exact": exact_id, "legacy": legacy_id, "shared_params_sha256": params, "shared_patch_sha256": patch})
    negative = []
    for index in range(15):
        rel = f"states/negative/{index:02d}.json"
        payload = json.dumps({"negative": index}).encode()
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(payload)
        negative.append({"id": f"negative-{index}", "file": rel, "bytes": len(payload), "sha256": sha(payload)})
    return {
        "counts": dict(module.EXPECTED_COUNTS),
        "positive_cases": positive,
        "negative_cases": negative,
        "cross_version_pairs": pairs,
        "recipe_identities": [{"index": i, "name": f"Recipe {i}", "revision": 1, "catalog_version": 1} for i in range(48)],
        "preset_references": [{"index": i, "name": f"Preset {i}", "patch_sha256": "a" * 64} for i in range(128)],
    }


def validate_matrix(matrix, root):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "matrix.json"
        path.write_text(json.dumps(matrix), encoding="utf-8")
        checks = []
        module.validate_matrix(path, root, checks)
        return checks


def main():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        good_zip = tmp / "good.zip"
        make_zip(good_zip)
        checks = validate_zip(good_zip)
        expect("synthetic-package-valid", all(row["status"] == "passed" for row in checks))
        expect("format-v1-moduleinfo-optional", status(checks, "forge-moduleinfo-binding") == "passed")

        valid_v2 = tmp / "valid-v2.zip"
        make_zip(valid_v2, "valid-v2")
        expect("moduleinfo-valid-v2", all(row["status"] == "passed" for row in validate_zip(valid_v2)))

        missing_moduleinfo = tmp / "missing-moduleinfo.zip"
        make_zip(missing_moduleinfo, "missing-moduleinfo-member")
        expect("missing-moduleinfo-member-rejected", status(validate_zip(missing_moduleinfo), "forge-moduleinfo-binding") == "failed")

        bad_moduleinfo_hash = tmp / "bad-moduleinfo-hash.zip"
        make_zip(bad_moduleinfo_hash, "moduleinfo-hash-mismatch")
        expect("moduleinfo-hash-mismatch-rejected", status(validate_zip(bad_moduleinfo_hash), "forge-moduleinfo-binding") == "failed")

        bad_moduleinfo_schema = tmp / "bad-moduleinfo-schema.zip"
        make_zip(bad_moduleinfo_schema, "moduleinfo-schema-mismatch")
        expect("moduleinfo-schema-mismatch-rejected", status(validate_zip(bad_moduleinfo_schema), "forge-moduleinfo-binding") == "failed")

        legacy_v2 = tmp / "legacy-v2.zip"
        make_zip(legacy_v2, "legacy-v2")
        expect("legacy-format-v2-moduleinfo-optional", all(row["status"] == "passed" for row in validate_zip(legacy_v2)))
        required_checks = []
        module.validate_zip(legacy_v2, REV, required_checks, require_moduleinfo=True)
        expect("required-moduleinfo-absence-rejected", status(required_checks, "forge-moduleinfo-binding") == "failed")

        wrong = tmp / "wrong-platform.zip"
        make_zip(wrong, "wrong-platform-row")
        expect("wrong-platform-module-rejected", status(validate_zip(wrong), "forge-module-manifest-rows") == "failed")

        notice = tmp / "notice.zip"
        make_zip(notice, "missing-exact-vst3-notice")
        expect("suffixed-vst3-notice-rejected", status(validate_zip(notice), "forge-required-notices") == "failed")

        bad_arch = tmp / "bad-architecture.zip"
        make_zip(bad_arch, "invalid-architecture-type")
        expect("invalid-architecture-type-rejected", status(validate_zip(bad_arch), "forge-module-manifest-rows") == "failed")

        corrupt = tmp / "corrupt.zip"
        make_zip(corrupt)
        raw = bytearray(corrupt.read_bytes())
        needle = b'"source_commit"'
        offset = raw.index(needle) + 5
        raw[offset] ^= 1
        corrupt.write_bytes(raw)
        try:
            corrupt_checks = validate_zip(corrupt)
            corrupt_reported = status(corrupt_checks, "forge-manifest-readable") == "failed"
        except Exception:
            corrupt_reported = False
        expect("corrupt-manifest-reported", corrupt_reported)

        matrix_root = tmp / "fixtures"
        matrix = make_matrix(matrix_root)
        matrix_checks = validate_matrix(matrix, matrix_root)
        expect("synthetic-matrix-valid", all(row["status"] == "passed" for row in matrix_checks))

        duplicate = copy.deepcopy(matrix)
        duplicate["cross_version_pairs"] = [duplicate["cross_version_pairs"][0]] * 176
        expect("duplicate-pairs-rejected", status(validate_matrix(duplicate, matrix_root), "forge-cross-version-pairs") == "failed")

        missing_hash = copy.deepcopy(matrix)
        missing_hash["cross_version_pairs"][0].pop("shared_params_sha256")
        missing_hash["positive_cases"][0].pop("params_sha256")
        missing_hash["positive_cases"][1].pop("params_sha256")
        expect("missing-pair-hash-rejected", status(validate_matrix(missing_hash, matrix_root), "forge-cross-version-pairs") == "failed")

        missing_recipe = copy.deepcopy(matrix)
        missing_recipe["recipe_identities"][0].pop("name")
        expect("missing-recipe-name-rejected", status(validate_matrix(missing_recipe, matrix_root), "forge-recipe-identities") == "failed")

        missing_preset = copy.deepcopy(matrix)
        missing_preset["preset_references"][0].pop("index")
        expect("missing-preset-index-rejected", status(validate_matrix(missing_preset, matrix_root), "forge-preset-references") == "failed")

        before = good_zip.read_bytes()
        result = subprocess.run(
            [sys.executable, "-B", str(MODULE_PATH), "--zip", str(good_zip), "--json", str(good_zip), "--expected-source-revision", REV],
            capture_output=True,
        )
        expect("json-input-overwrite-refused", result.returncode == 2 and good_zip.read_bytes() == before)

        result = subprocess.run(
            [sys.executable, "-B", str(MODULE_PATH), "--matrix", str(tmp / "matrix-only.json"), "--require-moduleinfo", "--expected-source-revision", REV],
            capture_output=True,
        )
        expect("matrix-only-moduleinfo-requirement-refused", result.returncode == 2)
    print("forge-package fixtures: 19 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
