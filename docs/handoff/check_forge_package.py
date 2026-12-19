"""Validate standalone Forge VST3 package structure and portable-state fixtures.

Python 3.10+. This is Release Engineering preflight/acceptance automation; it
does not claim host compatibility, signing, notarization or audio parity.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile
import zlib

TOOL = "check_forge_package"
SCRIPT_DIR = Path(__file__).resolve().parent
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
EXPECTED_COUNTS = {
    "cross_version_pairs": 176,
    "negative_cases": 15,
    "positive_cases": 352,
    "presets": 128,
    "recipe_identities": 48,
}
NOTICE_NAMES = ("blake3", "rustfft", "serde_json", "vst3")
MODULE_NAMES = {"linux": "Forge.so", "windows": "Forge.vst3"}
OS_SUFFIXES = {"linux": "linux", "windows": "win"}
ARCHITECTURES = {"linux": {"x86_64", "aarch64"}, "windows": {"x86_64", "arm64"}}
REQUIRED_PACKAGE_FILES = {
    "manifest.json",
    "THIRD_PARTY_LICENSES.md",
    "LICENSE-APACHE",
    "LICENSE-MIT",
    "README.txt",
}
CLASS_ID = "52495a5a464f52474553594e00000001"
MODULEINFO_BUNDLE_PATH = "Contents/Resources/moduleinfo.json"
MODULEINFO_ARCHIVE_PATH = "Forge.vst3/Contents/Resources/moduleinfo.json"
LINUX_EXPORTS = ["GetPluginFactory", "ModuleEntry", "ModuleExit"]
LINUX_BANNED_DEPENDENCY_PREFIXES = (
    "libasound",
    "libegl",
    "libgdk",
    "libgl",
    "libjack",
    "libpipewire",
    "libpulse",
    "libqt",
    "libsdl",
    "libwayland",
    "libx11",
    "libxcb",
)


def elf_u16(data, offset):
    return int.from_bytes(data[offset:offset + 2], "little")


def elf_u32(data, offset):
    return int.from_bytes(data[offset:offset + 4], "little")


def elf_u64(data, offset):
    return int.from_bytes(data[offset:offset + 8], "little")


def elf64_sections(data):
    if len(data) < 64 or data[:4] != b"\x7fELF":
        raise ValueError("linux module has no valid ELF header")
    if data[4] != 2 or data[5] != 1 or data[6] != 1:
        raise ValueError("linux module must be a little-endian ELF64 object")
    section_offset = elf_u64(data, 0x28)
    entry_size = elf_u16(data, 0x3A)
    count = elf_u16(data, 0x3C)
    if section_offset == 0 or count == 0 or entry_size < 64:
        raise ValueError("linux module has no usable ELF section table")
    if section_offset + count * entry_size > len(data):
        raise ValueError("linux module has a truncated ELF section table")
    sections = []
    for index in range(count):
        offset = section_offset + index * entry_size
        sections.append({
            "type": elf_u32(data, offset + 4),
            "offset": elf_u64(data, offset + 24),
            "size": elf_u64(data, offset + 32),
            "link": elf_u32(data, offset + 40),
            "entsize": elf_u64(data, offset + 56),
        })
    return sections


def elf_section_bytes(data, section, what):
    end = section["offset"] + section["size"]
    if end > len(data) or end < section["offset"]:
        raise ValueError(f"linux module has a truncated {what} section")
    return data[section["offset"]:end]


def elf_cstring(strings, offset):
    if offset >= len(strings):
        raise ValueError("linux module has an out-of-range dynamic string")
    end = strings.find(b"\0", offset)
    if end < 0:
        raise ValueError("linux module has an unterminated dynamic string")
    return strings[offset:end].decode("ascii")


def linux_dynamic_abi(data):
    sections = elf64_sections(data)
    try:
        dynsym = next(section for section in sections if section["type"] == 11)
        dynamic = next(section for section in sections if section["type"] == 6)
    except StopIteration as error:
        raise ValueError("linux module is missing ELF dynamic symbol/dynamic sections") from error
    for section in (dynsym, dynamic):
        if section["link"] >= len(sections):
            raise ValueError("linux module has an invalid dynamic string section link")
    dynsym_data = elf_section_bytes(data, dynsym, "dynamic symbol")
    dynstr_data = elf_section_bytes(data, sections[dynsym["link"]], "dynamic string")
    if dynsym["entsize"] < 24 or len(dynsym_data) % dynsym["entsize"] != 0:
        raise ValueError("linux module has malformed dynamic symbol entries")
    exported = []
    for index in range(len(dynsym_data) // dynsym["entsize"]):
        offset = index * dynsym["entsize"]
        name_offset = elf_u32(dynsym_data, offset)
        info = dynsym_data[offset + 4]
        section_index = elf_u16(dynsym_data, offset + 6)
        if name_offset and section_index != 0 and info >> 4 in (1, 2):
            exported.append(elf_cstring(dynstr_data, name_offset))
    duplicates = sorted({name for name in exported if exported.count(name) > 1})
    if duplicates:
        raise ValueError(f"linux module has duplicate dynamic exports {duplicates}")
    required = sorted(LINUX_EXPORTS)
    actual = sorted(exported)
    if actual != required:
        missing = sorted(set(required) - set(actual))
        extra = sorted(set(actual) - set(required))
        raise ValueError(f"linux module dynamic exports do not match the exact VST3 ABI (missing {missing}, extra {extra})")
    dynamic_data = elf_section_bytes(data, dynamic, "dynamic")
    dynamic_strings = elf_section_bytes(data, sections[dynamic["link"]], "dynamic string")
    if dynamic["entsize"] < 16 or len(dynamic_data) % dynamic["entsize"] != 0:
        raise ValueError("linux module has malformed dynamic entries")
    needed = []
    for index in range(len(dynamic_data) // dynamic["entsize"]):
        offset = index * dynamic["entsize"]
        tag = elf_u64(dynamic_data, offset)
        value = elf_u64(dynamic_data, offset + 8)
        if tag == 1:
            needed.append(elf_cstring(dynamic_strings, value))
    banned = sorted(name for name in set(needed) if name.lower().startswith(LINUX_BANNED_DEPENDENCY_PREFIXES))
    if banned:
        raise ValueError(f"linux module has direct GUI/audio dynamic dependencies {banned}")


def module_format_error(platform, payload, declared_architecture):
    if platform == "linux":
        if not payload.startswith(b"\x7fELF"):
            return "linux module has the wrong binary format"
        try:
            machine = int.from_bytes(payload[18:20], "little")
            architecture = {0x3E: "x86_64", 0xB7: "aarch64"}.get(machine)
            if architecture is None:
                return f"unsupported linux module architecture 0x{machine:x}"
            if architecture != declared_architecture:
                return f"linux module architecture {architecture} does not match manifest {declared_architecture}"
            linux_dynamic_abi(payload)
        except ValueError as error:
            return str(error)
        return None
    if platform == "windows":
        if not payload.startswith(b"MZ"):
            return "windows module has the wrong binary format"
        pe = int.from_bytes(payload[0x3C:0x40], "little")
        if len(payload) < pe + 6 or payload[pe:pe + 4] != b"PE\0\0":
            return "windows module has no valid PE header"
        machine = int.from_bytes(payload[pe + 4:pe + 6], "little")
        architecture = {0x8664: "x86_64", 0xAA64: "arm64"}.get(machine)
        if architecture is None:
            return f"unsupported windows module architecture 0x{machine:x}"
        if architecture != declared_architecture:
            return f"windows module architecture {architecture} does not match manifest {declared_architecture}"
        if b"GetPluginFactory" not in payload:
            return "windows module is missing export GetPluginFactory"
        return None
    return "unsupported module platform"


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def sha256_bytes(payload):
    return hashlib.sha256(payload).hexdigest()


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_json_file(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None


def archive_integrity(zip_path):
    with tempfile.TemporaryDirectory() as tmp:
        report_path = Path(tmp) / "archive.json"
        result = subprocess.run(
            [sys.executable, "-B", str(SCRIPT_DIR / "check_archive_integrity.py"), str(zip_path), "--json", str(report_path)],
            capture_output=True,
            text=True,
            timeout=30,
        )
        report = read_json_file(report_path) or {}
        return result.returncode == 0 and bool(report.get("ok")), result.stdout.strip()


def moduleinfo_schema_consistent(document):
    if not isinstance(document, dict):
        return False
    factory = document.get("Factory Info") if isinstance(document.get("Factory Info"), dict) else {}
    flags = factory.get("Flags") if isinstance(factory.get("Flags"), dict) else {}
    classes = document.get("Classes") if isinstance(document.get("Classes"), list) else []
    if len(classes) != 1 or not isinstance(classes[0], dict):
        return False
    row = classes[0]
    return (
        document.get("Name") == "Forge"
        and isinstance(document.get("Version"), str)
        and bool(document["Version"])
        and factory.get("Vendor") == "RizzDAW"
        and factory.get("URL") == "https://github.com/mojomast/rizzdaw"
        and isinstance(factory.get("E-Mail"), str)
        and flags.get("Unicode") is True
        and flags.get("Classes Discardable") is False
        and flags.get("Component Non Discardable") is False
        and str(row.get("CID", "")).lower() == CLASS_ID
        and row.get("Category") == "Audio Module Class"
        and row.get("Name") == "Forge"
        and row.get("Vendor") == "RizzDAW"
        and row.get("Version") == document.get("Version")
        and row.get("SDKVersion") == "VST 3.8.0"
        and row.get("Sub Categories") == ["Instrument", "Synth"]
        and row.get("Class Flags") == 0
        and row.get("Cardinality") == 2147483647
        and row.get("Snapshots") == []
    )


def validate_zip(zip_path, expected_revision, checks, require_moduleinfo=False, context=None):
    if context is None:
        context = {}
    ok = True
    if not zip_path or not zip_path.is_file():
        return add(checks, "forge-package-zip-readable", False, f"ZIP is not a file: {zip_path}")
    archive_ok, detail = archive_integrity(zip_path)
    ok &= add(checks, "forge-archive-integrity", archive_ok,
              "raw archive member validation passes" if archive_ok else detail)
    try:
        archive = zipfile.ZipFile(zip_path)
    except (OSError, zipfile.BadZipFile) as error:
        return add(checks, "forge-package-zip-readable", False, f"cannot read ZIP: {error}")
    with archive:
        archive_names = archive.namelist()
        names = set(archive_names)
        ok &= add(checks, "forge-package-zip-readable", True, f"ZIP has {len(names)} entries")
        folded = {}
        for name in archive_names:
            folded.setdefault(name.casefold(), []).append(name)
        collisions = sorted(tuple(rows) for rows in folded.values() if len(rows) > 1)
        ok &= add(checks, "forge-package-case-collisions", not collisions,
                  "no archive paths collide case-insensitively" if not collisions else f"case-colliding paths: {collisions}")
        missing = REQUIRED_PACKAGE_FILES - names
        ok &= add(checks, "forge-package-required-files", not missing,
                  "required package metadata/license files are present" if not missing else "missing: " + ", ".join(sorted(missing)))
        try:
            manifest = json.loads(archive.read("manifest.json").decode("utf-8"))
        except (KeyError, UnicodeDecodeError, json.JSONDecodeError, zipfile.BadZipFile, zlib.error, EOFError, OSError):
            manifest = None
        ok &= add(checks, "forge-manifest-readable", isinstance(manifest, dict), "manifest.json is valid JSON")
        if not isinstance(manifest, dict):
            return False
        commit = manifest.get("source_commit")
        ok &= add(checks, "forge-source-commit-binding", commit == expected_revision,
                  f"manifest source commit is {commit}")
        ok &= add(checks, "forge-vst3-class-id", manifest.get("vst3_class_id") == CLASS_ID,
                  "manifest carries the expected VST3 class ID")
        modules = manifest.get("modules") if isinstance(manifest.get("modules"), dict) else {}
        context["manifest_modules"] = modules
        ok &= add(checks, "forge-modules-present", bool(modules), f"manifest declares {len(modules)} module(s)")
        module_identity_ok = True
        module_metadata_ok = True
        module_payloads_present = True
        module_payloads_ok = True
        module_format_ok = True
        format_errors = []
        for platform, row in modules.items():
            if not isinstance(row, dict):
                module_identity_ok = False
                continue
            bundle_path = row.get("bundle_path")
            digest = row.get("sha256")
            size = row.get("bytes")
            architecture = row.get("architecture")
            expected_bundle = None
            if platform in MODULE_NAMES and isinstance(architecture, str) and architecture in ARCHITECTURES.get(platform, set()):
                expected_bundle = f"Contents/{architecture}-{OS_SUFFIXES[platform]}/{MODULE_NAMES[platform]}"
            identity_ok = (platform in MODULE_NAMES and isinstance(bundle_path, str)
                           and not bundle_path.startswith("/") and ".." not in Path(bundle_path).parts
                           and expected_bundle is not None and bundle_path == expected_bundle)
            module_identity_ok &= identity_ok
            metadata_ok = HEX64.fullmatch(str(digest or "")) is not None and isinstance(size, int) and size > 0
            module_metadata_ok &= metadata_ok
            if not isinstance(bundle_path, str) or bundle_path.startswith("/") or ".." in Path(bundle_path).parts:
                continue
            archive_member = "Forge.vst3/" + bundle_path
            if archive_member not in names:
                module_payloads_present = False
                continue
            try:
                payload = archive.read(archive_member)
            except (KeyError, zipfile.BadZipFile, zlib.error, EOFError, OSError):
                module_payloads_present = False
                continue
            if metadata_ok and (len(payload) != size or sha256_bytes(payload) != digest):
                module_payloads_ok = False
            if identity_ok:
                error = module_format_error(platform, payload, architecture)
                if error:
                    module_format_ok = False
                    format_errors.append(f"{platform}: {error}")
        ok &= add(checks, "forge-module-identity", module_identity_ok,
                  "module rows declare supported platforms, architectures and exact canonical bundle paths")
        ok &= add(checks, "forge-module-manifest-metadata", module_metadata_ok,
                  "module rows declare valid nonzero sizes and SHA-256 hashes")
        ok &= add(checks, "forge-module-payloads-present", module_payloads_present,
                  "every declared module payload is present in the archive")
        ok &= add(checks, "forge-module-payloads-match", module_payloads_ok,
                  "present module payload bytes match manifest hashes and sizes")
        ok &= add(checks, "forge-module-platform-format", module_format_ok,
                  "module binary format, architecture and VST3 ABI shape match the declared platform" if module_format_ok else "; ".join(format_errors))
        moduleinfo_required = require_moduleinfo or "module_info" in manifest
        moduleinfo_ok = True
        moduleinfo_detail = "moduleinfo metadata is optional unless declared or explicitly required"
        if moduleinfo_required:
            row = manifest.get("module_info") if isinstance(manifest.get("module_info"), dict) else {}
            moduleinfo_file = row.get("file")
            moduleinfo_digest = row.get("sha256")
            payload = None
            document = None
            if moduleinfo_file == MODULEINFO_ARCHIVE_PATH and HEX64.fullmatch(str(moduleinfo_digest or "")) and moduleinfo_file in names:
                try:
                    payload = archive.read(moduleinfo_file)
                except (KeyError, zipfile.BadZipFile, zlib.error, EOFError, OSError):
                    payload = None
                if payload is not None:
                    try:
                        document = json.loads(payload.decode("utf-8"))
                    except (UnicodeDecodeError, json.JSONDecodeError):
                        document = None
            moduleinfo_ok = (
                moduleinfo_file == MODULEINFO_ARCHIVE_PATH
                and HEX64.fullmatch(str(moduleinfo_digest or "")) is not None
                and payload is not None
                and sha256_bytes(payload) == moduleinfo_digest
                and moduleinfo_schema_consistent(document)
            )
            if moduleinfo_ok and isinstance(document, dict):
                context["moduleinfo_version"] = document.get("Version")
            moduleinfo_detail = (
                "moduleinfo member, manifest hash and Unicode factory metadata are consistent"
                if moduleinfo_ok else
                "format-v2 packages must carry canonical moduleinfo with matching manifest hash and Unicode factory metadata"
            )
        ok &= add(checks, "forge-moduleinfo-binding", moduleinfo_ok, moduleinfo_detail)
        try:
            notices = archive.read("THIRD_PARTY_LICENSES.md").decode("utf-8")
        except (KeyError, UnicodeDecodeError, zipfile.BadZipFile, zlib.error, EOFError, OSError):
            notices = ""
        context["notices_text"] = notices
        notice_rows = re.findall(r"(?m)^- `([^`]+)`", notices)
        missing_notices = [name for name in NOTICE_NAMES if not any(row.startswith(name + " ") for row in notice_rows)]
        ok &= add(checks, "forge-required-notices", not missing_notices,
                  "required dependency notice rows are present" if not missing_notices else "missing: " + ", ".join(missing_notices))
        validation = manifest.get("validation") if isinstance(manifest.get("validation"), dict) else {}
        status = validation.get("status")
        validation_ok = status in {"not_supplied", "caller_supplied"}
        if status == "caller_supplied":
            validation_ok = validation.get("source_commit_matches_package") is True and validation.get("report_source_commit") == expected_revision
        ok &= add(checks, "forge-validation-evidence-binding", validation_ok,
                  f"validation status is {status}; caller-supplied reports must bind to the package source commit")
    return ok


def validate_matrix(matrix_path, fixture_root, checks):
    ok = True
    matrix = read_json_file(matrix_path) if matrix_path else None
    ok &= add(checks, "forge-matrix-readable", isinstance(matrix, dict), "portable-state matrix JSON is readable")
    if not isinstance(matrix, dict):
        return False
    counts = matrix.get("counts") if isinstance(matrix.get("counts"), dict) else {}
    counts_ok = all(counts.get(key) == value for key, value in EXPECTED_COUNTS.items())
    ok &= add(checks, "forge-matrix-count-contract", counts_ok,
              "matrix declares 352 positive, 15 negative, 176 cross-version pairs, 128 presets and 48 recipe identities")
    positive = matrix.get("positive_cases") if isinstance(matrix.get("positive_cases"), list) else []
    negative = matrix.get("negative_cases") if isinstance(matrix.get("negative_cases"), list) else []
    pairs = matrix.get("cross_version_pairs") if isinstance(matrix.get("cross_version_pairs"), list) else []
    recipes = matrix.get("recipe_identities") if isinstance(matrix.get("recipe_identities"), list) else []
    presets = matrix.get("preset_references") if isinstance(matrix.get("preset_references"), list) else []
    lengths_ok = (len(positive) == EXPECTED_COUNTS["positive_cases"] and len(negative) == EXPECTED_COUNTS["negative_cases"]
                  and len(pairs) == EXPECTED_COUNTS["cross_version_pairs"] and len(recipes) == EXPECTED_COUNTS["recipe_identities"]
                  and len(presets) == EXPECTED_COUNTS["presets"])
    ok &= add(checks, "forge-matrix-row-counts", lengths_ok, "matrix row counts match the declared fixture contract")

    fixture_rows_ok = True
    if fixture_root and fixture_root.is_dir():
        for row in positive + negative:
            if not isinstance(row, dict):
                fixture_rows_ok = False
                continue
            rel = row.get("file")
            rel_path = Path(rel) if isinstance(rel, str) else None
            safe_relative = rel_path is not None and not rel_path.is_absolute() and ".." not in rel_path.parts
            path = fixture_root / rel_path if safe_relative else None
            if not path or not path.is_file() or path.stat().st_size != row.get("bytes") or sha256_file(path) != row.get("sha256"):
                fixture_rows_ok = False
    else:
        fixture_rows_ok = False
    ok &= add(checks, "forge-fixture-file-hashes", fixture_rows_ok,
              "every positive and negative fixture file exists with matrix-recorded bytes and SHA-256")

    by_id = {row.get("id"): row for row in positive if isinstance(row, dict)}
    exact_ids = [pair.get("exact") for pair in pairs if isinstance(pair, dict)]
    legacy_ids = [pair.get("legacy") for pair in pairs if isinstance(pair, dict)]
    positive_ids = {row.get("id") for row in positive if isinstance(row, dict)}
    pair_coverage_ok = (len(exact_ids) == len(set(exact_ids)) == 176
                        and len(legacy_ids) == len(set(legacy_ids)) == 176
                        and not set(exact_ids) & set(legacy_ids)
                        and set(exact_ids) | set(legacy_ids) == positive_ids)
    pairs_ok = pair_coverage_ok
    for pair in pairs:
        if not isinstance(pair, dict):
            pairs_ok = False
            continue
        exact = by_id.get(pair.get("exact"))
        legacy = by_id.get(pair.get("legacy"))
        shared_params = pair.get("shared_params_sha256")
        shared_patch = pair.get("shared_patch_sha256")
        hashes_ok = (HEX64.fullmatch(str(shared_params or "")) is not None
                     and HEX64.fullmatch(str(shared_patch or "")) is not None)
        if (not exact or not legacy or not hashes_ok
                or exact.get("params_sha256") != shared_params or legacy.get("params_sha256") != shared_params
                or exact.get("patch_sha256") != shared_patch or legacy.get("patch_sha256") != shared_patch):
            pairs_ok = False
    ok &= add(checks, "forge-cross-version-pairs", pairs_ok,
              "every cross-version pair references exact/legacy fixtures with matching parameter and patch hashes")
    recipes_complete = all(isinstance(row, dict) and isinstance(row.get("index"), int)
                           and isinstance(row.get("name"), str) and bool(row["name"]) for row in recipes)
    recipes_ok = (recipes_complete
                  and len({row["index"] for row in recipes}) == 48
                  and len({row["name"] for row in recipes}) == 48
                  and all(isinstance(row.get("revision"), int) and row["revision"] > 0
                          and isinstance(row.get("catalog_version"), int) and row["catalog_version"] > 0 for row in recipes))
    ok &= add(checks, "forge-recipe-identities", recipes_ok,
              "48 unique nonzero immutable recipe identities are declared")
    presets_complete = all(isinstance(row, dict) and isinstance(row.get("index"), int)
                           and isinstance(row.get("name"), str) and bool(row["name"]) for row in presets)
    presets_ok = (presets_complete
                  and len({row["index"] for row in presets}) == 128
                  and len({row["name"] for row in presets}) == 128
                  and all(HEX64.fullmatch(str(row.get("patch_sha256", ""))) for row in presets))
    ok &= add(checks, "forge-preset-references", presets_ok,
              "128 unique factory preset references carry patch hashes")
    return ok


def validate_inventory(inventory_path, lockfile_path, context, checks, expected_target):
    ok = True
    inventory = read_json_file(inventory_path) if inventory_path else None
    ok &= add(checks, "forge-inventory-readable", isinstance(inventory, dict), "locked dependency/license inventory JSON is readable")
    if not isinstance(inventory, dict):
        return False
    basic_ok = (
        inventory.get("schema_version") == 1
        and inventory.get("tool") == "inventory_dependencies"
        and inventory.get("ok") is True
        and inventory.get("findings") == []
        and inventory.get("include_dev_dependencies") is False
    )
    ok &= add(checks, "forge-inventory-schema", basic_ok,
              "inventory is a passing locked runtime inventory without dev dependencies or findings")
    roots = inventory.get("root_package_names") if isinstance(inventory.get("root_package_names"), list) else []
    targets = inventory.get("target_triples") if isinstance(inventory.get("target_triples"), list) else []
    scope_ok = roots == ["forge-vst3"] and expected_target in targets
    ok &= add(checks, "forge-inventory-scope", scope_ok,
              f"inventory root is forge-vst3 and includes target {expected_target}")
    lock_ok = False
    if lockfile_path and lockfile_path.is_file() and HEX64.fullmatch(str(inventory.get("cargo_lock_sha256", ""))):
        lock_ok = inventory.get("cargo_lock_sha256") == sha256_file(lockfile_path)
    ok &= add(checks, "forge-inventory-lockfile-current", lock_ok,
              "inventory Cargo.lock hash matches the exact locked dependency file" if lock_ok else
              "inventory Cargo.lock hash is missing or does not match the supplied lockfile (stale inventory)")
    packages = inventory.get("packages") if isinstance(inventory.get("packages"), list) else []
    count_ok = isinstance(inventory.get("package_count"), int) and inventory.get("package_count") == len(packages) and bool(packages)
    ok &= add(checks, "forge-inventory-package-count", count_ok,
              f"inventory declares {inventory.get('package_count')} packages and carries {len(packages)} rows")
    by_name = {}
    rows_ok = isinstance(packages, list) and bool(packages)
    for row in packages:
        if not isinstance(row, dict) or not isinstance(row.get("name"), str):
            rows_ok = False
            continue
        by_name.setdefault(row["name"], []).append(row)
    root_rows = by_name.get("forge-vst3", [])
    root_ok = len(root_rows) == 1 and root_rows[0].get("scopes") == ["root"] and root_rows[0].get("license") == "MIT OR Apache-2.0" and bool(root_rows[0].get("version"))
    rows_ok &= root_ok
    dependency_versions = {}
    for name in NOTICE_NAMES:
        rows = by_name.get(name, [])
        if len(rows) != 1:
            rows_ok = False
            continue
        row = rows[0]
        dependency_versions[name] = row.get("version")
        registry_checksum_ok = row.get("source_kind") != "registry" or HEX64.fullmatch(str(row.get("checksum", ""))) is not None
        if ("runtime" not in (row.get("scopes") if isinstance(row.get("scopes"), list) else [])
                or not isinstance(row.get("version"), str) or not row["version"]
                or not isinstance(row.get("license"), str) or not row["license"]
                or not registry_checksum_ok):
            rows_ok = False
    ok &= add(checks, "forge-inventory-required-dependencies", rows_ok,
              "root and required runtime dependencies carry exact versions, licenses, scopes and registry checksums")
    notices = context.get("notices_text", "")
    notice_versions = {}
    for notice_row in re.findall(r"(?m)^- `([^`]+)`", notices):
        name, separator, version = notice_row.partition(" ")
        if separator:
            notice_versions[name] = version
    notice_match_ok = bool(notices) and all(notice_versions.get(name) == dependency_versions.get(name) for name in NOTICE_NAMES)
    ok &= add(checks, "forge-notice-inventory-version-match", notice_match_ok,
              "bundled notice dependency versions exactly match the locked inventory" if notice_match_ok else
              "bundled notices are absent or name/version rows do not match the locked inventory")
    moduleinfo_version = context.get("moduleinfo_version")
    root_version = root_rows[0].get("version") if root_rows and isinstance(root_rows[0], dict) else None
    version_ok = bool(root_version) and moduleinfo_version == root_version
    ok &= add(checks, "forge-moduleinfo-inventory-version-match", version_ok,
              f"moduleinfo version {moduleinfo_version} matches locked root package version {root_version}")
    return ok


def validate_external_hashes(zip_path, inventory_path, expected_zip_sha256, expected_inventory_sha256, expected_module_sha256, context, checks):
    ok = True
    if expected_zip_sha256:
        actual = sha256_file(zip_path) if zip_path and zip_path.is_file() else None
        ok &= add(checks, "forge-external-zip-hash", actual == expected_zip_sha256,
                  f"ZIP SHA-256 is {actual}")
    if expected_inventory_sha256:
        actual = sha256_file(inventory_path) if inventory_path and inventory_path.is_file() else None
        ok &= add(checks, "forge-external-inventory-hash", actual == expected_inventory_sha256,
                  f"inventory SHA-256 is {actual}")
    modules = context.get("manifest_modules") if isinstance(context.get("manifest_modules"), dict) else {}
    for platform, expected in sorted(expected_module_sha256.items()):
        row = modules.get(platform) if isinstance(modules.get(platform), dict) else {}
        actual = row.get("sha256")
        ok &= add(checks, f"forge-external-{platform}-module-hash", actual == expected,
                  f"{platform} manifest module SHA-256 is {actual}")
    return ok


def parse_module_hash(value):
    platform, separator, digest = value.partition("=")
    if not separator or platform not in MODULE_NAMES or not HEX64.fullmatch(digest):
        raise ValueError("expected platform=sha256 with platform linux or windows")
    return platform, digest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zip", type=Path, help="standalone Forge package ZIP")
    parser.add_argument("--matrix", type=Path, help="portable-state matrix.json")
    parser.add_argument("--fixture-root", type=Path, help="portable-state fixture root containing states/")
    parser.add_argument("--expected-source-revision", required=True)
    parser.add_argument("--require-moduleinfo", action="store_true", help="require canonical format-v2 moduleinfo metadata even if the manifest omits module_info")
    parser.add_argument("--inventory", type=Path, help="locked runtime dependency/license inventory JSON for the exact plugin source")
    parser.add_argument("--lockfile", type=Path, help="exact plugins/forge-vst3/Cargo.lock used to generate the inventory")
    parser.add_argument("--expected-target", default="x86_64-unknown-linux-gnu", help="release target triple expected in the inventory")
    parser.add_argument("--expected-zip-sha256", help="externally recorded SHA-256 of the package ZIP")
    parser.add_argument("--expected-inventory-sha256", help="externally recorded SHA-256 of the inventory JSON")
    parser.add_argument("--expected-module-sha256", action="append", default=[], metavar="PLATFORM=SHA256", help="externally recorded module hash for linux or windows; repeatable")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if not HEX40.fullmatch(args.expected_source_revision):
        print("ERROR: --expected-source-revision must be a full lowercase commit", file=sys.stderr)
        return 2
    if not args.zip and not args.matrix:
        print("ERROR: supply --zip and/or --matrix", file=sys.stderr)
        return 2
    if args.require_moduleinfo and not args.zip:
        print("ERROR: --require-moduleinfo requires --zip", file=sys.stderr)
        return 2
    if args.inventory and not args.zip:
        print("ERROR: --inventory requires --zip so notices/moduleinfo can be cross-checked", file=sys.stderr)
        return 2
    if args.inventory and not args.lockfile:
        print("ERROR: --inventory requires --lockfile for stale-inventory detection", file=sys.stderr)
        return 2
    if args.expected_zip_sha256 and not HEX64.fullmatch(args.expected_zip_sha256):
        print("ERROR: --expected-zip-sha256 must be lowercase SHA-256", file=sys.stderr)
        return 2
    if args.expected_inventory_sha256 and not HEX64.fullmatch(args.expected_inventory_sha256):
        print("ERROR: --expected-inventory-sha256 must be lowercase SHA-256", file=sys.stderr)
        return 2
    if (args.expected_zip_sha256 or args.expected_module_sha256) and not args.zip:
        print("ERROR: external artifact hash checks require --zip", file=sys.stderr)
        return 2
    try:
        expected_module_hashes = dict(parse_module_hash(value) for value in args.expected_module_sha256)
    except ValueError as error:
        print(f"ERROR: --expected-module-sha256: {error}", file=sys.stderr)
        return 2
    if len(expected_module_hashes) != len(args.expected_module_sha256):
        print("ERROR: duplicate --expected-module-sha256 platform", file=sys.stderr)
        return 2
    if args.json:
        output = args.json.resolve()
        inputs = [path.resolve() for path in (args.zip, args.matrix, args.inventory, args.lockfile) if path]
        if output in inputs:
            print("ERROR: --json must not overwrite an input file", file=sys.stderr)
            return 2
    checks = []
    context = {}
    ok = True
    if args.zip:
        ok &= validate_zip(args.zip, args.expected_source_revision, checks, require_moduleinfo=args.require_moduleinfo, context=context)
    if args.inventory:
        ok &= validate_inventory(args.inventory, args.lockfile, context, checks, args.expected_target)
    ok &= validate_external_hashes(args.zip, args.inventory, args.expected_zip_sha256, args.expected_inventory_sha256, expected_module_hashes, context, checks)
    if args.matrix:
        ok &= validate_matrix(args.matrix, args.fixture_root, checks)
    report = {
        "schema_version": 1,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "expected_source_revision": args.expected_source_revision,
        "inputs": {
            "zip": str(args.zip) if args.zip else None,
            "inventory": str(args.inventory) if args.inventory else None,
            "lockfile": str(args.lockfile) if args.lockfile else None,
            "matrix": str(args.matrix) if args.matrix else None,
        },
        "external_expectations": {
            "zip_sha256": args.expected_zip_sha256,
            "inventory_sha256": args.expected_inventory_sha256,
            "module_sha256": expected_module_hashes,
            "target": args.expected_target,
        },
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
    print(f"forge-package: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
