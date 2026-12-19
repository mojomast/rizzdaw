#!/usr/bin/env python3
"""Offline Forge portable-state versus canonical patch/program/version checker."""
import argparse
import copy
import hashlib
import io
import json
import re
import subprocess
import sys
import tarfile
from pathlib import Path

try:
    import jsonschema
except ImportError:  # precise failed row rather than an import traceback
    jsonschema = None

MATRIX_PATH = "plugins/forge-vst3/fixtures/portable-state/matrix.json"
FIXTURE_PREFIX = "plugins/forge-vst3/fixtures/portable-state/"
SCHEMA_PATH = "docs/schema/forge-patch.schema.json"
CANONICAL_FILES = [
    SCHEMA_PATH,
    "crates/rizz-dsp/src/forge/params.rs",
    "crates/rizz-dsp/src/forge/params/catalog.rs",
    "crates/rizz-dsp/src/forge/presets/mod.rs",
    "crates/rizz-dsp/src/forge/presets/library.rs",
    "crates/rizz-dsp/src/forge/recipes.rs",
]
PLUGIN_FILES = [
    "plugins/forge-vst3/fixtures/portable-state",
    "crates/rizz-engine/src/forge_live.rs",
    "plugins/forge-vst3/src/controller.rs",
]
INTEGRATOR_FILES = [
    "crates/rizz-vm/src/forge.rs",
    "crates/rizz-vm/src/forge/control.rs",
    "crates/rizz-vm/src/forge/modulation.rs",
    "experimental/rune/src/studio/forge/matrix.rs",
    "apps/rizzdaw-cli/tests/forge.rs",
    "crates/rizz-engine/src/forge_print.rs",
]
RATES = ["1/4", "1/8", "1/8T", "1/16"]
BYTE_SHARED_FILES = [
    SCHEMA_PATH,
    "crates/rizz-dsp/src/forge/params.rs",
    "crates/rizz-dsp/src/forge/params/catalog.rs",
    "crates/rizz-dsp/src/forge/presets/mod.rs",
    "crates/rizz-dsp/src/forge/presets/library.rs",
]
HEX64 = re.compile(r"[0-9a-f]{64}\Z")


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def add(checks, code, passed, detail):
    checks.append({
        "code": code,
        "status": "passed" if passed else "failed",
        "detail": detail,
    })
    return passed


def compact_json(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":"))


def strict_object(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError(f"duplicate JSON object key {key!r}")
        out[key] = value
    return out


def strict_json(data, what):
    try:
        return json.loads(data, object_pairs_hook=strict_object)
    except (ValueError, TypeError, UnicodeDecodeError) as error:
        raise ValueError(f"{what}: {error}") from error


def git_output(repo, args):
    return subprocess.check_output(["git", "-C", str(repo)] + args)


def resolve_revision(repo, revision):
    commit = git_output(repo, ["rev-parse", "--verify", f"{revision}^{{commit}}"]).decode().strip()
    tree = git_output(repo, ["rev-parse", f"{commit}^{{tree}}"]).decode().strip()
    return commit, tree


def read_revision(repo, revision, paths):
    commit, tree = resolve_revision(repo, revision)
    archive = git_output(repo, ["archive", commit] + paths)
    files = {}
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tar:
        for member in tar.getmembers():
            if member.isfile():
                data = tar.extractfile(member)
                files[member.name] = data.read() if data else b""
    return {
        "revision": commit,
        "tree": tree,
        "files": files,
    }


def split_top(text):
    rows = []
    current = ""
    depth = 0
    quoted = False
    escaped = False
    for char in text:
        if quoted:
            current += char
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                quoted = False
            continue
        if char == '"':
            quoted = True
            current += char
            continue
        if char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
        if char == "," and depth == 0:
            rows.append(current.strip())
            current = ""
        else:
            current += char
    if current.strip():
        rows.append(current.strip())
    return rows


def number(text):
    return float(text + "0" if text.endswith(".") else text)


def debug_float(value):
    return repr(float(value))


def display_float(value):
    value = float(value)
    return str(int(value)) if value.is_integer() else repr(value)


def parse_color(text):
    if text in ("Plain", "Pattern"):
        return text, []
    match = re.fullmatch(r"(\w+)\((.*)\)", text)
    if not match:
        raise ValueError(f"unsupported preset color {text}")
    return match.group(1), split_top(match.group(2))


def parse_rates(text):
    if text == "RATES":
        return RATES[:]
    if text.startswith("[") and text.endswith("]"):
        return [json.loads(row) for row in split_top(text[1:-1])]
    raise ValueError(f"unsupported preset rates {text}")


def parse_presets(source):
    presets = []
    bank = None
    key_range = None
    lines = source.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index].strip()
        header = re.match(r'"([^"]+)"\s+"([^"]+)"\s+\[(\d+),(\d+)\]\s+=>\s+\{', line)
        if header:
            bank = header.group(1)
            key_range = [int(header.group(3)), int(header.group(4))]
            index += 1
            while index < len(lines):
                rowline = lines[index].strip()
                if rowline.startswith("}") or not rowline:
                    break
                if rowline.startswith('"'):
                    parts = split_top(rowline.rstrip(";"))
                    if len(parts) != 11:
                        raise ValueError(f"preset row has {len(parts)} fields: {rowline}")
                    color, color_args = parse_color(parts[10])
                    presets.append({
                        "bank": bank,
                        "key_range": key_range,
                        "name": json.loads(parts[0]),
                        "genre": json.loads(parts[1]),
                        "character": json.loads(parts[2]),
                        "table": json.loads(parts[3]),
                        "position": number(parts[4]),
                        "cutoff": number(parts[5]),
                        "resonance": number(parts[6]),
                        "depth": number(parts[7]),
                        "drive": number(parts[8]),
                        "rates": parse_rates(parts[9]),
                        "color": (color, color_args),
                    })
                index += 1
        index += 1
    return presets


def expand_preset(preset, noise_tables):
    sync = preset["rates"][0]
    shape = "steps" if preset["color"][0] == "Sequence" else "sine"
    patch = (
        f'{{"version":1,"preset":"{preset["name"]}","set":{{"osc1.table":"{preset["table"]}",'
        f'"osc1.pos":{debug_float(preset["position"])},"osc1.level":0.45,"filter1.mode":"low",'
        f'"filter1.cutoff":{debug_float(preset["cutoff"])},"filter1.resonance":{debug_float(preset["resonance"])},'
        f'"lfo1.global":true,"lfo1.origin":"transport","lfo1.shape":"{shape}","lfo1.sync":"{sync}",'
        '"lfo1.bipolar":true'
    )
    if preset["drive"] != 0:
        patch += f', "filter1.drive":{debug_float(preset["drive"])}'
    copies = 1
    extra = ""
    if preset["table"] in noise_tables:
        patch += ', "osc2.table":"Basic","osc2.pos":0.0,"osc2.level":0.045'
    color, args = preset["color"]
    if color == "Plain":
        pass
    elif color == "Rise":
        seconds = number(args[0])
        patch += (
            f', "env1.attack":{display_float(seconds / 10)},"env1.release":0.62,'
            f'"env2.attack":{display_float(seconds / 10)},"env2.sustain":1.0'
        )
        extra += ',{"slot":2,"source":"env2","dest":"filter1.cutoff","depth":0.56},{"slot":3,"source":"env2","dest":"osc1.pos","depth":0.63}'
    elif color == "Sequence":
        values = [int(row) for row in split_top(args[0].strip("[]"))]
        patch += ', "lfo1.count":4'
        for index, value in enumerate(values):
            patch += f', "lfo1.step.{index + 1}.value":{display_float(value / 100)}'
        extra += ',{"slot":2,"source":"lfo1","dest":"osc1.level","depth":0.45}'
    elif color == "Swell":
        attack, release = map(number, args)
        copies = 3
        patch += (
            f', "env1.attack":{display_float(attack / 10)},"env1.release":{display_float(release)},'
            '"osc1.random":0.6,"osc1.spread":0.9'
        )
    elif color == "Pattern":
        patch += ', "lfo1.phase":0.25'
        patch += ', "lfo1.pattern":{"mode":"reset","steps":['
        for index, rate in enumerate(preset["rates"]):
            if index:
                patch += ","
            patch += f'{{"length":"1/4","rate":"{rate}"}}'
        patch += "]}"
    elif color == "Mouth":
        extra = f',{{"slot":2,"source":"lfo1","dest":"osc1.pos","depth":{args[0]}}}'
    elif color == "Stack":
        copies = int(args[0])
        cents = number(args[1])
        patch += (
            f', "osc1.detune":{display_float(cents / 100)},"osc1.spread":0.88,'
            '"osc1.blend":0.72,"osc1.random":0.42'
        )
    elif color == "Slide":
        time = number(args[0])
        patch += (
            f', "mode":"legato","glide.time":{display_float(time / 2)},"glide.trigger":"legato",'
            '"env1.decay":0.76,"env1.sustain":0.18'
        )
    elif color == "Snap":
        decay = number(args[0])
        patch += (
            f', "env1.attack":0.0002,"env1.decay":{display_float(decay)},"env1.sustain":0.06,'
            '"env1.release":0.42'
        )
    elif color == "Bend":
        patch += f', "osc1.warp.mode":"bend","osc1.warp.amount":{args[0]}'
    else:
        raise ValueError(f"unsupported preset color {color}")
    patch += (
        f', "osc1.unison":{copies}}},"route":[{{"slot":1,"source":"lfo1","dest":"filter1.cutoff",'
        f'"depth":{debug_float(preset["depth"])}}}{extra}]}}'
    )
    return patch


def parse_recipe_catalog(source):
    rows = []
    family = None
    for line in source.splitlines():
        family_match = re.match(r"^    ([A-Z][A-Za-z]+) \{\s*$", line)
        if family_match:
            family = family_match.group(1)
        row = re.match(r'^\s*\d+\s*=>\s*"([^"]+)"\s*,', line)
        if row and family:
            rows.append((row.group(1), family))
        if line.startswith("    }"):
            family = None
    return rows


def recipe_patch(name):
    return json.dumps({
        "version": 1,
        "set": {
            "osc1.table": name,
            "osc1.pos": 0.5,
            "osc1.level": 0.45,
            "filter1.cutoff": 0.625,
            "filter1.resonance": 0.2,
        },
    }, ensure_ascii=False, allow_nan=False, separators=(",", ":"), sort_keys=True)


def validate_patch_semantics(patch):
    errors = []
    settings = patch.get("set") if isinstance(patch.get("set"), dict) else {}
    for index in range(1, 5):
        prefix = f"lfo{index}"
        pattern = settings.get(f"{prefix}.pattern")
        free = settings.get(f"{prefix}.sync") == "free"
        origin = settings.get(f"{prefix}.origin", "transport")
        if pattern is not None and free:
            errors.append(f"{prefix}: rate pattern combined with free speed")
        if (not free and origin == "free") or (origin != "transport" and settings.get(f"{prefix}.global") is True):
            errors.append(f"{prefix}: non-transport origin combined with shared/synced playback")
    rows = patch.get("route") or []
    occupied = set()
    if isinstance(rows, list):
        for row in rows:
            if isinstance(row, dict) and isinstance(row.get("slot"), int):
                slot = row["slot"]
                if slot in occupied:
                    errors.append(f"duplicate matrix slot {slot}")
                occupied.add(slot)
    for key in settings:
        match = re.fullmatch(r"matrix\.(\d+)\.depth", key)
        if match and int(match.group(1)) not in occupied:
            errors.append(f"depth override for unpopulated matrix slot {match.group(1)}")
    return errors


def rewrite_matrix(files, matrix):
    files[MATRIX_PATH] = (json.dumps(matrix, indent=2) + "\n").encode()


def mutate_fixture_state(files, matrix, case_id, mutate):
    row = next(row for row in matrix["positive_cases"] if row["id"] == case_id)
    path = FIXTURE_PREFIX + row["file"]
    state = strict_json(files[path], case_id)
    mutate(state)
    data = compact_json(state).encode()
    files[path] = data
    row["bytes"] = len(data)
    row["sha256"] = sha256_bytes(data)
    row["patch_sha256"] = sha256_bytes(state["patch"].encode())
    row["params_sha256"] = sha256_bytes(compact_json(state["params"]).encode())
    return state


SYNTHETIC_SLOT = 2
SYNTHETIC_VIA = "macro8"
SYNTHETIC_DEPTH = -0.5
SYNTHETIC_DEPTH_OVERRIDE = 0.75
SYNTHETIC_DEPTH_OVERRIDE_PLAIN = 0.5


def synthetic_route_patch():
    return {
        "version": 1,
        "set": {
            "matrix.2.depth": SYNTHETIC_DEPTH_OVERRIDE,
        },
        "route": [
            {
                "slot": SYNTHETIC_SLOT,
                "source": "env3",
                "via": SYNTHETIC_VIA,
                "dest": "osc2.pos",
                "depth": SYNTHETIC_DEPTH,
            }
        ],
    }


def synthetic_route_state(base_state, state_class):
    state = copy.deepcopy(base_state)
    state["patch"] = compact_json(synthetic_route_patch())
    if state_class == "legacy":
        state.pop("recipes", None)
    return state


def roundtrip_portable_state(state):
    payload = compact_json(state).encode()
    decoded = strict_json(payload, "synthetic portable state")
    patch_text = decoded["patch"]
    patch = strict_json(patch_text, "synthetic portable patch")
    return payload, decoded, patch_text, patch


def synthetic_route_audit(patch):
    categories = set()
    errors = []
    routes = patch.get("route")
    route = None
    if isinstance(routes, list):
        route = next((row for row in routes if isinstance(row, dict) and row.get("slot") == SYNTHETIC_SLOT), None)
    if route is None:
        categories.update(("structure", "via", "depth"))
        errors.append(f"missing populated matrix slot {SYNTHETIC_SLOT}")
    else:
        if route.get("via") != SYNTHETIC_VIA:
            categories.add("via")
            errors.append(f"via is {route.get('via')!r}, expected {SYNTHETIC_VIA!r}")
        if route.get("source") != "env3" or route.get("dest") != "osc2.pos" or route.get("depth") != SYNTHETIC_DEPTH:
            categories.add("structure")
            errors.append("synthetic route source/destination/base depth changed")
    settings = patch.get("set") if isinstance(patch.get("set"), dict) else {}
    override = settings.get(f"matrix.{SYNTHETIC_SLOT}.depth")
    if not isinstance(override, (int, float)) or isinstance(override, bool):
        categories.add("depth")
        errors.append(f"depth override is {override!r}, expected {SYNTHETIC_DEPTH_OVERRIDE}")
    elif override != SYNTHETIC_DEPTH_OVERRIDE:
        categories.add("depth")
        errors.append(f"depth override is stale at {override}, expected {SYNTHETIC_DEPTH_OVERRIDE}")
    elif -1.0 + 2.0 * override != SYNTHETIC_DEPTH_OVERRIDE_PLAIN:
        categories.add("depth")
        errors.append("canonical linear depth conversion does not produce the expected signed depth")
    return sorted(categories), errors


def validate(plugin, integrator):
    checks = []
    context = {
        "plugin_revision": plugin["revision"],
        "plugin_tree": plugin["tree"],
        "integrator_revision": integrator["revision"],
        "integrator_tree": integrator["tree"],
    }
    ok = True
    pfiles = plugin["files"]
    sfiles = integrator["files"]

    missing_plugin = [path for path in CANONICAL_FILES + ["crates/rizz-engine/src/forge_live.rs", MATRIX_PATH] if path not in pfiles]
    missing_integrator = [path for path in CANONICAL_FILES + INTEGRATOR_FILES if path not in sfiles]
    ok &= add(checks, "forge-portable-inputs-present", not missing_plugin and not missing_integrator,
              "all required portable/canonical input files are present" if not missing_plugin and not missing_integrator else
              f"missing plugin {missing_plugin}, integrator {missing_integrator}")
    if missing_plugin or missing_integrator:
        return False, checks, context

    shared = []
    shared_mismatch = []
    shared_hashes = {}
    for path in BYTE_SHARED_FILES:
        same = pfiles[path] == sfiles[path]
        shared.append(same)
        shared_hashes[path] = sha256_bytes(pfiles[path])
        if not same:
            shared_mismatch.append(path)
    ok &= add(checks, "forge-portable-canonical-files-shared", all(shared),
              "schema, parameter catalog and preset library are byte-identical across P and S"
              if all(shared) else "differing canonical files: " + ", ".join(shared_mismatch))
    context["canonical_file_sha256"] = shared_hashes

    recipes_p = parse_recipe_catalog(pfiles["crates/rizz-dsp/src/forge/recipes.rs"].decode())
    recipes_s = parse_recipe_catalog(sfiles["crates/rizz-dsp/src/forge/recipes.rs"].decode())
    def implementation_suffix(data):
        start = data.find(b"fn bell")
        end = data.find(b"\n#[cfg(test)]", start)
        if start < 0 or end < 0:
            return None
        return data[start:end]
    suffix_p = implementation_suffix(pfiles["crates/rizz-dsp/src/forge/recipes.rs"])
    suffix_s = implementation_suffix(sfiles["crates/rizz-dsp/src/forge/recipes.rs"])
    math_same = suffix_p is not None and suffix_p == suffix_s
    context["recipe_math_suffix_sha256"] = sha256_bytes(suffix_p) if suffix_p is not None else None
    ok &= add(checks, "forge-portable-recipe-implementation-alignment", recipes_p == recipes_s and math_same,
              f"both pins expose {len(recipes_p)} recipes in the same order/families with identical implementation suffix")
    try:
        matrix = strict_json(pfiles[MATRIX_PATH], "portable matrix")
    except ValueError as error:
        add(checks, "forge-portable-matrix-readable", False, str(error))
        return False, checks, context
    matrix_ok = (
        matrix.get("schema") == "forge-portable-state-matrix/v1"
        and matrix.get("session_version") == 1
        and isinstance(matrix.get("positive_cases"), list)
        and isinstance(matrix.get("negative_cases"), list)
        and isinstance(matrix.get("cross_version_pairs"), list)
        and isinstance(matrix.get("recipe_identities"), list)
        and isinstance(matrix.get("preset_references"), list)
    )
    ok &= add(checks, "forge-portable-matrix-readable", matrix_ok,
              "portable matrix schema/version/top-level arrays are readable")
    if not matrix_ok:
        return False, checks, context

    counts = matrix.get("counts", {})
    counts_ok = (
        counts.get("recipe_identities") == len(matrix["recipe_identities"])
        and counts.get("presets") == len(matrix["preset_references"])
        and counts.get("positive_cases") == len(matrix["positive_cases"])
        and counts.get("negative_cases") == len(matrix["negative_cases"])
        and counts.get("cross_version_pairs") == len(matrix["cross_version_pairs"])
    )
    ok &= add(checks, "forge-portable-matrix-counts", counts_ok,
              f"matrix counts are internally exact: {json.dumps(counts, sort_keys=True)}")

    recipe_rows_ok = len(matrix["recipe_identities"]) == len(recipes_p) == 48 and recipes_p == recipes_s
    mismatched_recipes = []
    if recipe_rows_ok:
        for index, (row, (name, family)) in enumerate(zip(matrix["recipe_identities"], recipes_p)):
            if (row.get("index"), row.get("name"), row.get("family")) != (index, name, family):
                mismatched_recipes.append(index)
            if not isinstance(row.get("revision"), int) or row["revision"] <= 0:
                mismatched_recipes.append(index)
            if row.get("catalog_version") != matrix.get("recipe_catalog_version"):
                mismatched_recipes.append(index)
    recipe_rows_ok = recipe_rows_ok and not mismatched_recipes
    ok &= add(checks, "forge-portable-recipe-version-map", recipe_rows_ok,
              "48 matrix recipe identities exactly match canonical order/name/family with nonzero revisions and the catalog version")
    context["recipe_catalog_version"] = matrix.get("recipe_catalog_version")

    live = pfiles["crates/rizz-engine/src/forge_live.rs"].decode()
    program_match = re.search(r"pub const PROGRAM: usize = (\d+);", live)
    count_match = re.search(r"pub const PARAM_COUNT: usize = (\d+);", live)
    program_index = int(program_match.group(1)) if program_match else None
    param_count = int(count_match.group(1)) if count_match else None
    program_surface_ok = (
        program_index == 13
        and param_count == matrix.get("parameter_count") == 14
        and "pub fn normalized_program" in live
        and "pub fn program_index_for_normalized" in live
        and "presets::ALL.len()" in live
    )
    ok &= add(checks, "forge-portable-program-surface", program_surface_ok,
              "host-neutral PROGRAM index 13, 14-parameter bank and preset-count normalized program mapping are pinned")

    schema = strict_json(pfiles[SCHEMA_PATH], "Forge patch schema")
    if jsonschema is not None and hasattr(jsonschema, "Draft202012Validator"):
        jsonschema.Draft202012Validator.check_schema(schema)
        validator = jsonschema.Draft202012Validator(schema)
        schema_available = True
    else:
        validator = None
        schema_available = False
    ok &= add(checks, "forge-portable-patch-schema-available", schema_available,
              "jsonschema Draft202012 validator is available and accepts the shared schema")

    presets = parse_presets(pfiles["crates/rizz-dsp/src/forge/presets/library.rs"].decode())
    noise_tables = {name for name, family in recipes_p if family == "Noise"}
    canonical_presets = []
    canonical_error = None
    try:
        for preset in presets:
            patch = expand_preset(preset, noise_tables)
            canonical_presets.append({
                "name": preset["name"],
                "patch": patch,
                "sha256": sha256_bytes(patch.encode()),
            })
    except (ValueError, KeyError, IndexError, TypeError) as error:
        canonical_error = str(error)
    preset_count_ok = canonical_error is None and len(canonical_presets) == len(matrix["preset_references"]) == 128
    reference_mismatches = []
    if preset_count_ok:
        for index, (row, canonical) in enumerate(zip(matrix["preset_references"], canonical_presets)):
            if row.get("index") != index or row.get("name") != canonical["name"] or row.get("patch_sha256") != canonical["sha256"]:
                reference_mismatches.append(row.get("name", index))
    ok &= add(checks, "forge-portable-canonical-preset-reference-map", preset_count_ok and not reference_mismatches,
              "128 independently expanded canonical preset patch hashes exactly match matrix references"
              if preset_count_ok and not reference_mismatches else
              f"preset expansion/reference mismatch count {len(reference_mismatches)}; error {canonical_error}")

    fixture_errors = []
    states = {}
    fingerprint_mismatches = []
    patch_schema_errors = []
    semantic_errors = []
    route_stats = {
        "positive_cases_with_routes": 0,
        "route_rows": 0,
        "via_routes": 0,
        "depth_overrides": 0,
        "rate_patterns": 0,
    }
    for row in matrix["positive_cases"]:
        try:
            path = FIXTURE_PREFIX + row["file"]
            data = pfiles[path]
            state = strict_json(data, row["id"])
            patch_text = state["patch"]
            patch = strict_json(patch_text, row["id"] + " patch")
            params = state["params"]
            if len(data) != row.get("bytes") or sha256_bytes(data) != row.get("sha256"):
                fingerprint_mismatches.append((row["id"], "fixture"))
            if sha256_bytes(patch_text.encode()) != row.get("patch_sha256"):
                fingerprint_mismatches.append((row["id"], "patch"))
            if sha256_bytes(compact_json(params).encode()) != row.get("params_sha256"):
                fingerprint_mismatches.append((row["id"], "params"))
            if validator:
                patch_schema_errors.extend((row["id"], error.message) for error in validator.iter_errors(patch))
            semantic_errors.extend((row["id"], error) for error in validate_patch_semantics(patch))
            routes = patch.get("route") or []
            if routes:
                route_stats["positive_cases_with_routes"] += 1
                route_stats["route_rows"] += len(routes)
                route_stats["via_routes"] += sum(1 for route in routes if isinstance(route, dict) and "via" in route)
            route_stats["depth_overrides"] += sum(1 for key in patch.get("set", {}) if re.fullmatch(r"matrix\.\d+\.depth", key))
            route_stats["rate_patterns"] += sum(1 for key in patch.get("set", {}) if re.fullmatch(r"lfo[1-4]\.pattern", key))
            states[row["id"]] = {
                "row": row,
                "state": state,
                "patch_text": patch_text,
                "patch": patch,
                "params": params,
            }
        except (KeyError, TypeError, ValueError) as error:
            fixture_errors.append((row.get("id"), str(error)))
    ok &= add(checks, "forge-portable-fixture-fingerprints", not fixture_errors and not fingerprint_mismatches,
              f"all {len(matrix['positive_cases'])} positive fixture byte, patch and params fingerprints are current"
              if not fixture_errors and not fingerprint_mismatches else
              f"fixture errors {fixture_errors[:3]}, fingerprint mismatches {fingerprint_mismatches[:3]}")

    negative_mismatches = []
    for row in matrix["negative_cases"]:
        try:
            data = pfiles[FIXTURE_PREFIX + row["file"]]
            if len(data) != row.get("bytes") or sha256_bytes(data) != row.get("sha256"):
                negative_mismatches.append(row["id"])
        except KeyError:
            negative_mismatches.append(row.get("id"))
    ok &= add(checks, "forge-portable-negative-fixture-fingerprints", not negative_mismatches,
              f"all {len(matrix['negative_cases'])} negative fixture hashes are current"
              if not negative_mismatches else "negative fixture mismatches: " + ", ".join(map(str, negative_mismatches[:5])))

    patch_validation_ok = not patch_schema_errors and not semantic_errors
    ok &= add(checks, "forge-portable-canonical-patch-validation", patch_validation_ok,
              "every portable patch validates against the shared canonical patch schema plus route/rate dependent constraints"
              if patch_validation_ok else
              f"schema errors {patch_schema_errors[:3]}, semantic errors {semantic_errors[:3]}")

    canonical_mismatches = []
    canonical_compared = 0
    for case_id, info in states.items():
        row = info["row"]
        expected = None
        if row["kind"] == "preset" and 0 <= row["subject_index"] < len(canonical_presets):
            canonical = canonical_presets[row["subject_index"]]
            if row["subject_name"] == canonical["name"]:
                expected = canonical["patch"]
        elif row["kind"] == "recipe" and 0 <= row["subject_index"] < len(matrix["recipe_identities"]):
            name = matrix["recipe_identities"][row["subject_index"]].get("name")
            if row["subject_name"] == name:
                expected = recipe_patch(name)
        if expected is not None:
            canonical_compared += 1
            if info["patch_text"] != expected:
                canonical_mismatches.append(case_id)
    canonical_map_ok = canonical_compared == len(states) and not canonical_mismatches
    ok &= add(checks, "forge-portable-canonical-patch-map", canonical_map_ok,
              f"all {canonical_compared} positive fixture patches exactly match independently expanded canonical preset/recipe patches"
              if canonical_map_ok else
              f"compared {canonical_compared}/{len(states)}, mismatches {canonical_mismatches[:5]}")

    session_errors = []
    recipe_identity_errors = []
    program_mismatches = []
    preset_count = len(matrix["preset_references"])
    default_program = next((row["index"] for row in matrix["preset_references"] if row.get("name") == "Wobble 1/8T"), 0)
    recipe_identity_by_name = {row["name"]: row for row in matrix["recipe_identities"]}
    for case_id, info in states.items():
        row = info["row"]
        state = info["state"]
        if state.get("version") != matrix.get("session_version"):
            session_errors.append((case_id, "session version"))
        if info["patch"].get("version") != 1:
            session_errors.append((case_id, "patch version"))
        if len(info["params"]) != matrix.get("parameter_count") or any(not isinstance(x, (int, float)) or not 0 <= x <= 1 for x in info["params"]):
            session_errors.append((case_id, "params shape"))
        expected_program = row["subject_index"] if row["kind"] == "preset" else default_program
        expected_normalized = expected_program / (preset_count - 1)
        if program_index is not None and info["params"][program_index] != expected_normalized:
            program_mismatches.append(case_id)
        references = [info["patch"].get("set", {}).get("osc1.table"), info["patch"].get("set", {}).get("osc2.table", "Basic")]
        recipes_field = state.get("recipes")
        if row["state_class"] == "legacy":
            if "recipes" in state:
                recipe_identity_errors.append((case_id, "legacy carries recipes"))
        else:
            if not isinstance(recipes_field, dict) or sorted(recipes_field) != ["osc1", "osc2"]:
                recipe_identity_errors.append((case_id, "exact recipes shape"))
            else:
                for slot, actual in zip(("osc1", "osc2"), references):
                    entry = recipes_field.get(slot, {})
                    canonical = recipe_identity_by_name.get(actual, {})
                    if (entry.get("name") != actual or entry.get("revision") != canonical.get("revision")
                            or entry.get("catalog_version") != matrix.get("recipe_catalog_version")):
                        recipe_identity_errors.append((case_id, slot))
    sessions_ok = not session_errors and not recipe_identity_errors and not program_mismatches
    ok &= add(checks, "forge-portable-program-version-map", sessions_ok,
              "session/patch versions, exact/legacy recipe identities and normalized factory-program positions match canonical evidence"
              if sessions_ok else
              f"session errors {session_errors[:3]}, recipe errors {recipe_identity_errors[:3]}, program mismatches {program_mismatches[:3]}")

    pair_errors = []
    route_pair_mismatches = []
    for pair in matrix["cross_version_pairs"]:
        exact = states.get(pair.get("exact"))
        legacy = states.get(pair.get("legacy"))
        if not exact or not legacy:
            pair_errors.append((pair.get("exact"), pair.get("legacy"), "missing"))
            continue
        if exact["patch_text"] != legacy["patch_text"] or exact["params"] != legacy["params"]:
            pair_errors.append((pair.get("exact"), pair.get("legacy"), "content"))
        if exact["row"].get("patch_sha256") != pair.get("shared_patch_sha256") or exact["row"].get("params_sha256") != pair.get("shared_params_sha256"):
            pair_errors.append((pair.get("exact"), pair.get("legacy"), "fingerprint"))
        if (exact["patch"].get("route") or []) != (legacy["patch"].get("route") or []):
            route_pair_mismatches.append(pair.get("exact"))
    pairs_ok = not pair_errors
    ok &= add(checks, "forge-portable-cross-version-parity", pairs_ok,
              f"all {len(matrix['cross_version_pairs'])} exact/legacy pairs share patch bytes, parameter bytes and fingerprints"
              if pairs_ok else f"pair errors {pair_errors[:3]}")

    synthetic_errors = []
    synthetic_context = {}
    synthetic_ok = False
    try:
        pair = matrix["cross_version_pairs"][0]
        exact_base = states[pair["exact"]]["state"]
        legacy_base = states[pair["legacy"]]["state"]
        exact_state = synthetic_route_state(exact_base, "exact")
        legacy_state = synthetic_route_state(legacy_base, "legacy")
        exact_payload, exact_roundtrip, exact_patch_text, exact_patch = roundtrip_portable_state(exact_state)
        legacy_payload, legacy_roundtrip, legacy_patch_text, legacy_patch = roundtrip_portable_state(legacy_state)
        if compact_json(exact_roundtrip).encode() != exact_payload or compact_json(legacy_roundtrip).encode() != legacy_payload:
            synthetic_errors.append("portable-state JSON round trip is not byte stable")
        if exact_patch_text != legacy_patch_text or exact_roundtrip["params"] != legacy_roundtrip["params"]:
            synthetic_errors.append("synthetic exact/legacy patch or params diverged")
        if "recipes" not in exact_roundtrip or "recipes" in legacy_roundtrip:
            synthetic_errors.append("synthetic exact/legacy recipe identity shape diverges from portable convention")
        for label, patch in (("exact", exact_patch), ("legacy", legacy_patch)):
            categories, audit_errors = synthetic_route_audit(patch)
            if categories:
                synthetic_errors.extend(f"{label}: {error}" for error in audit_errors)
            semantic = validate_patch_semantics(patch)
            if semantic:
                synthetic_errors.extend(f"{label}: {error}" for error in semantic)
            if validator:
                synthetic_errors.extend(
                    f"{label} schema: {error.message}" for error in validator.iter_errors(patch)
                )
        descriptor_source = pfiles["crates/rizz-dsp/src/forge/params/catalog.rs"].decode()
        depth_descriptor_pinned = 'param(concat!("matrix.",$n,".depth"),"r",-1.,1.,0.,Linear' in descriptor_source
        if not depth_descriptor_pinned:
            synthetic_errors.append("canonical matrix depth descriptor is not the pinned linear -1..1 mapping")
        synthetic_context = {
            "slot": SYNTHETIC_SLOT,
            "source": "env3",
            "via": SYNTHETIC_VIA,
            "dest": "osc2.pos",
            "base_depth": SYNTHETIC_DEPTH,
            "depth_override_wire": SYNTHETIC_DEPTH_OVERRIDE,
            "depth_override_plain": SYNTHETIC_DEPTH_OVERRIDE_PLAIN,
            "exact_payload_sha256": sha256_bytes(exact_payload),
            "legacy_payload_sha256": sha256_bytes(legacy_payload),
            "patch_sha256": sha256_bytes(exact_patch_text.encode()),
            "depth_descriptor_pinned": depth_descriptor_pinned,
        }
        synthetic_ok = not synthetic_errors
    except (KeyError, IndexError, TypeError, ValueError) as error:
        synthetic_errors.append(str(error))
    context["synthetic_route_roundtrip"] = synthetic_context
    ok &= add(checks, "forge-portable-synthetic-via-depth-roundtrip", synthetic_ok,
              "synthetic exact/legacy portable states round-trip one via-scaled route and one distinct normalized depth override byte-exactly; schema, occupied-slot semantics and linear -1..1 conversion pass"
              if synthetic_ok else "synthetic route errors: " + "; ".join(synthetic_errors[:5]))

    positive_corpus_gaps = []
    if route_stats["via_routes"] == 0:
        positive_corpus_gaps.append("via-scaled matrix routes")
    if route_stats["depth_overrides"] == 0:
        positive_corpus_gaps.append("matrix depth overrides")
    coverage_gaps = [] if synthetic_ok else positive_corpus_gaps
    routes_ok = (
        route_stats["positive_cases_with_routes"] > 0
        and route_stats["route_rows"] > 0
        and not route_pair_mismatches
        and synthetic_ok
    )
    context["nonscalar_route_stats"] = route_stats
    context["positive_corpus_coverage_gaps"] = positive_corpus_gaps
    context["coverage_gaps"] = coverage_gaps
    ok &= add(checks, "forge-portable-nonscalar-route-preservation", routes_ok,
              f"{route_stats['route_rows']} corpus routes across {route_stats['positive_cases_with_routes']} portable cases plus one synthetic via/depth exact/legacy round trip survive; positive-corpus gaps covered synthetically: {json.dumps(positive_corpus_gaps)}"
              if routes_ok else f"route stats {route_stats}, pair mismatches {route_pair_mismatches[:3]}, synthetic errors {synthetic_errors[:3]}")

    forge_rs = sfiles["crates/rizz-vm/src/forge.rs"].decode()
    modulation = sfiles["crates/rizz-vm/src/forge/modulation.rs"].decode()
    matrix_ui = sfiles["experimental/rune/src/studio/forge/matrix.rs"].decode()
    integrator_route_ok = (
        '"route":self.current' in forge_rs
        and "pub fn set_route_present" in modulation
        and "pub fn cycle_route" in modulation
        and "pub fn route(&mut self" in modulation
        and "pub fn routes_via" in modulation
        and "depth_override" in modulation
        and ".denormalize(normalized)" in modulation
        and "depth_overridden" in modulation
        and "draft.set_route_present" in matrix_ui
        and "cycle(d, slot, field, back)" in matrix_ui
        and "matrix.{slot}.depth" in matrix_ui
    )
    ok &= add(checks, "forge-integrator-nonscalar-route-carry", integrator_route_ok,
              "integrator Draft request, matrix editor, via feedback and canonical depth-override denormalization carry non-scalar routes")
    adapter_tests = sfiles["apps/rizzdaw-cli/tests/forge.rs"].decode()
    context["integrator_adapter_test_sha256"] = sha256_bytes(sfiles["apps/rizzdaw-cli/tests/forge.rs"])
    adapter_ok = (
        '"via":"macro8"' in adapter_tests
        and 'assert_eq!(data["route"], json!([route(1), route(16)]));' in adapter_tests
        and '"route":routes' in adapter_tests
        and 'spec["fields"]["route"]["maxItems"], 16' in adapter_tests
    )
    ok &= add(checks, "forge-integrator-adapter-route-evidence", adapter_ok,
              "pinned adapter tests exercise 16-slot route transport, via-scaled routes, ordering normalization and invalid-route rejection")
    forge_print = sfiles["crates/rizz-engine/src/forge_print.rs"].decode()
    fingerprint_ok = "bank.fingerprint()" in forge_print and '"tables":tables' in forge_print and "inputs.upstream" in forge_print
    ok &= add(checks, "forge-integrator-print-fingerprint-binding", fingerprint_ok,
              "integrator compatibility print key binds ordered generated-table content fingerprints")
    return ok, checks, context


def selftest_cases(base_plugin):
    cases = []

    def stale_patch(files, matrix):
        pair = matrix["cross_version_pairs"][0]
        rows = [row for row in matrix["positive_cases"] if row["id"] in (pair["exact"], pair["legacy"])]
        stale = "0" + rows[0]["patch_sha256"][1:]
        for row in rows:
            row["patch_sha256"] = stale
        pair["shared_patch_sha256"] = stale
        rewrite_matrix(files, matrix)
    cases.append(("stale-patch-fingerprint", stale_patch, {"forge-portable-fixture-fingerprints"}))

    def lost_route(files, matrix):
        pair = matrix["cross_version_pairs"][0]
        exact_id = pair["exact"]
        legacy_id = pair["legacy"]
        new_hash = None
        for case_id in (exact_id, legacy_id):
            def remove_route(state):
                patch = strict_json(state["patch"], "mutation patch")
                patch.pop("route", None)
                state["patch"] = compact_json(patch)
            state = mutate_fixture_state(files, matrix, case_id, remove_route)
            new_hash = sha256_bytes(state["patch"].encode())
        pair["shared_patch_sha256"] = new_hash
        exact_row = next(row for row in matrix["positive_cases"] if row["id"] == exact_id)
        for reference in matrix["preset_references"]:
            if reference["index"] == exact_row["subject_index"]:
                reference["patch_sha256"] = new_hash
        rewrite_matrix(files, matrix)
    cases.append(("lost-nonscalar-route", lost_route, {"forge-portable-canonical-patch-map", "forge-portable-canonical-preset-reference-map"}))

    def wrong_program(files, matrix):
        pair = matrix["cross_version_pairs"][0]
        shared_hash = None
        for case_id in (pair["exact"], pair["legacy"]):
            def mutate_program(state):
                state["params"][13] = 1.0 if state["params"][13] != 1.0 else 0.0
            state = mutate_fixture_state(files, matrix, case_id, mutate_program)
            shared_hash = sha256_bytes(compact_json(state["params"]).encode())
        pair["shared_params_sha256"] = shared_hash
        rewrite_matrix(files, matrix)
    cases.append(("wrong-program-map", wrong_program, {"forge-portable-program-version-map"}))
    return cases


def run(repo, plugin_revision, integrator_revision, include_selftest=False):
    plugin = read_revision(repo, plugin_revision, CANONICAL_FILES + PLUGIN_FILES)
    integrator = read_revision(repo, integrator_revision, CANONICAL_FILES + INTEGRATOR_FILES)
    ok, checks, context = validate(plugin, integrator)
    if include_selftest:
        for name, mutate, expected in selftest_cases(plugin):
            mutated = copy.deepcopy(plugin)
            matrix = strict_json(mutated["files"][MATRIX_PATH], "self-test matrix")
            mutate(mutated["files"], matrix)
            mutation_ok, mutation_checks, _ = validate(mutated, integrator)
            failed = {row["code"] for row in mutation_checks if row["status"] == "failed"}
            exact = failed == expected and not mutation_ok
            ok &= add(checks, f"forge-portable-selftest-{name}", exact,
                      f"mutated fixture fails exactly {sorted(expected)}"
                      if exact else f"mutated fixture failed {sorted(failed)}, expected exactly {sorted(expected)}")

        def strip_via(patch):
            patch["route"][0].pop("via", None)

        def stale_depth(patch):
            patch["set"][f"matrix.{SYNTHETIC_SLOT}.depth"] = 0.5

        for name, mutate, expected_categories in [
            ("stripped-via", strip_via, ["via"]),
            ("stale-depth-override", stale_depth, ["depth"]),
        ]:
            patch = synthetic_route_patch()
            mutate(patch)
            categories, errors = synthetic_route_audit(patch)
            exact = categories == expected_categories
            ok &= add(checks, f"forge-portable-selftest-{name}", exact,
                      f"mutated synthetic fixture is detected independently as {expected_categories}"
                      if exact else f"mutated synthetic fixture detected {categories} with errors {errors}, expected exactly {expected_categories}")
        mutated_integrator = copy.deepcopy(integrator)
        recipe_path = "crates/rizz-dsp/src/forge/recipes.rs"
        mutated_integrator["files"][recipe_path] = mutated_integrator["files"][recipe_path].replace(
            b"(-0.5 * ((x - center) / width).powi(2)).exp()",
            b"(-0.6 * ((x - center) / width).powi(2)).exp()",
            1,
        )
        mutation_ok, mutation_checks, _ = validate(plugin, mutated_integrator)
        failed = {row["code"] for row in mutation_checks if row["status"] == "failed"}
        expected = {"forge-portable-recipe-implementation-alignment"}
        exact = failed == expected and not mutation_ok
        ok &= add(checks, "forge-portable-selftest-stale-recipe-implementation", exact,
                  "unchanged portable recipe revisions cannot hide canonical recipe implementation drift"
                  if exact else f"mutated recipe implementation failed {sorted(failed)}, expected exactly {sorted(expected)}")
    return ok, checks, context


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    parser.add_argument("--plugin-revision", required=True)
    parser.add_argument("--integrator-revision", required=True)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    ok, checks, context = run(args.repo, args.plugin_revision, args.integrator_revision, args.self_test)
    for row in checks:
        print(("PASS" if row["status"] == "passed" else "FAIL") + f" {row['code']}: {row['detail']}")
    print(f"forge-portable-compat: {sum(row['status'] == 'passed' for row in checks)} passed, {sum(row['status'] == 'failed' for row in checks)} failed")
    result = {
        "schema_version": 1,
        "tool": "check_forge_portable_compat",
        "ok": ok,
        "checks": checks,
        "passed_count": sum(row["status"] == "passed" for row in checks),
        "failed_count": sum(row["status"] == "failed" for row in checks),
        **context,
    }
    if args.json:
        args.json.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
