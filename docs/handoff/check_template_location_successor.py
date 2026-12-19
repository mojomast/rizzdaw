"""Validate exact evidence for the template-location successor correction.

Python 3.10+. This is an acceptance-evidence checker for the Windows-owned
successor over dbef78e2 that prepares the project home for New projects before
opening the chooser. It verifies exact git identity/ancestry, static source
effect shape, required regression-test presence, and the physical evidence
matrix requested by the owner. It does not execute Windows GUI tests.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import os
import subprocess
import sys
import tempfile

TOOL = "check_template_location_successor"
SCHEMA_VERSION = 1
HEX40 = re.compile(r"^[0-9a-f]{40}$")
BASE_REVISION = "dbef78e2648715077db70e86d5e25525b2e9f67b"
BASE_TREE = "de43f42588433b22e4ded63c35d5483a8f420d6e"
REQUIRED_TEST = "open_adopts_save_target_and_saves_in_place"
REQUIRED_PHYSICAL_ROWS = {
    "ctrl_n_new_absent_home",
    "ctrl_n_new_existing_home",
    "ctrl_n_new_obstructed_home_visible_failure",
    "mru_install_not_selected",
    "cancel_no_install_writes",
    "sibling_project_take_location",
    "ordinary_save_as",
    "in_place_save_regression",
    "welcome_refusal_no_overlap_1280x800",
    "welcome_refusal_bounded_1024x640_logical",
    "studio_footer_refusal_no_overlap",
}


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def load_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8")), None
    except (OSError, json.JSONDecodeError) as exc:
        return None, str(exc)


def git(repo, args, text=True):
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=text, timeout=10)


def git_stdout(repo, args):
    result = git(repo, args)
    return result.stdout.strip() if result.returncode == 0 else None


def is_ancestor(repo, ancestor, descendant):
    return git(repo, ["merge-base", "--is-ancestor", ancestor, descendant]).returncode == 0


def git_file(repo, revision, path):
    result = git(repo, ["show", f"{revision}:{path}"], text=False)
    if result.returncode != 0:
        return None
    try:
        return result.stdout.decode("utf-8")
    except UnicodeDecodeError:
        return None


def function_region(source, marker):
    start = source.find(marker)
    if start < 0:
        return ""
    opening = source.find("{", start)
    if opening < 0:
        return ""
    depth = 0
    for pos in range(opening, len(source)):
        if source[pos] == "{":
            depth += 1
        elif source[pos] == "}":
            depth -= 1
            if depth == 0:
                return source[start:pos + 1]
    return source[start:]




def mask_rust(source):
    """Mask comments and string/character literals while preserving offsets."""
    chars = list(source)
    i = 0
    block_depth = 0
    while i < len(chars):
        if block_depth:
            if source.startswith("/*", i):
                block_depth += 1
                chars[i] = chars[i + 1] = " "
                i += 2
                continue
            if source.startswith("*/", i):
                block_depth -= 1
                chars[i] = chars[i + 1] = " "
                i += 2
                continue
            if chars[i] != "\n":
                chars[i] = " "
            i += 1
            continue
        if source.startswith("//", i):
            end = source.find("\n", i)
            end = len(source) if end < 0 else end
            for pos in range(i, end):
                chars[pos] = " "
            i = end
            continue
        if source.startswith("/*", i):
            block_depth = 1
            chars[i] = chars[i + 1] = " "
            i += 2
            continue
        if chars[i] in ('"', "'"):
            quote = chars[i]
            chars[i] = " "
            i += 1
            while i < len(chars):
                current = chars[i]
                chars[i] = " " if current != "\n" else "\n"
                if current == "\\":
                    i += 1
                    if i < len(chars) and chars[i] != "\n":
                        chars[i] = " "
                elif current == quote:
                    i += 1
                    break
                i += 1
            continue
        i += 1
    return "".join(chars)


def matching_delimiter(masked, opening, left, right):
    depth = 0
    for pos in range(opening, len(masked)):
        if masked[pos] == left:
            depth += 1
        elif masked[pos] == right:
            depth -= 1
            if depth == 0:
                return pos
    return -1


def brace_span(masked, open_pos):
    close = matching_delimiter(masked, open_pos, "{", "}")
    return (open_pos, close) if close >= 0 else None


def containing_if_new(masked, position, region_start, region_end):
    for match in re.finditer(r"\bif\s+new\s*\{", masked[region_start:region_end]):
        start = region_start + match.start()
        open_pos = region_start + match.end() - 1
        span = brace_span(masked, open_pos)
        if span and span[0] < position < span[1]:
            return span
    return None


def nested_function_position(masked, position, region_start):
    for index, match in enumerate(re.finditer(r"\bfn\s+[A-Za-z_][A-Za-z0-9_]*", masked[region_start:position])):
        if index == 0:
            continue
        open_pos = masked.find("{", region_start + match.end(), position)
        if open_pos < 0:
            continue
        span = brace_span(masked, open_pos)
        if span and span[0] < position < span[1]:
            return True
    return False


def destination_is_project_home(masked, source, argument, before):
    # Deliberately restrict the static gate to the reviewed literal correction.
    # Binding/indirection is left to physical evidence review because parent or
    # otherwise wrong destinations otherwise produce realistic false positives.
    del masked, source, before
    arg = " ".join(argument.strip().lstrip("&").split())
    return arg == "crate::projects_dir()"



def helper_preparation_shape(session):
    """Validate the exact delegated preparation helper shape, if present.

    The accepted successor may delegate creation to prepare_project_home, but
    the static gate must still bind both ends: the helper writes to its own
    path parameter with an error mapping, and save_dialog invokes that helper
    with exactly crate::projects_dir() on the New-only path before the chooser.
    """
    helper = function_region(session, "fn prepare_project_home")
    if not helper:
        return False, "prepare_project_home helper is missing"
    masked = mask_rust(helper)
    signature = re.search(r"\bfn\s+prepare_project_home\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*&\s*Path", masked)
    if not signature:
        return False, "prepare_project_home does not take a single recognizable &Path parameter"
    parameter = signature.group(1)
    create_pattern = r"\bcreate_dir_all\s*\(\s*" + re.escape(parameter) + r"\s*\)"
    create_match = re.search(create_pattern, masked)
    if not create_match:
        return False, "prepare_project_home does not create exactly its path parameter"
    tail = masked[create_match.end():]
    if ".map_err" not in tail:
        return False, "prepare_project_home does not map creation failure to a visible-refusal message"
    literal_text = helper[create_match.end():]
    if "cannot create the project home" not in literal_text:
        return False, "prepare_project_home error text does not name the project-home creation failure"
    return True, "prepare_project_home creates its exact path parameter and maps failure to a project-home refusal"


def delegated_new_preparation(session, region, region_start):
    """Validate the delegated exact New-only pre-chooser invocation shape."""
    masked_all = mask_rust(session)
    masked = masked_all[region_start:region_start + len(region)]
    options_pos = masked.find("let options")
    if options_pos < 0:
        return False, "save_dialog chooser construction is not recognizable"
    pattern = (r"\bif\s+new\s*&&\s*let\s+Err\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)\s*=\s*"
               r"prepare_project_home\s*\(")
    match = re.search(pattern, masked)
    if not match or match.start() >= options_pos:
        return False, "no New-only delegated preparation before chooser options"
    open_paren = masked.find("(", match.end() - 1)
    close_paren = matching_delimiter(masked, open_paren, "(", ")")
    if open_paren < 0 or close_paren < 0:
        return False, "delegated preparation invocation is malformed"
    absolute_open = region_start + open_paren
    absolute_close = region_start + close_paren
    argument = session[absolute_open + 1:absolute_close]
    if not destination_is_project_home(masked_all, session, argument, region_start + match.start()):
        return False, "delegated preparation destination is not the exact reviewed crate::projects_dir() expression"
    branch_open = masked.find("{", close_paren)
    if branch_open < 0 or branch_open >= options_pos:
        return False, "delegated preparation error branch is missing before chooser options"
    branch_span = brace_span(masked, branch_open)
    if not branch_span:
        return False, "delegated preparation error branch is unterminated"
    branch = masked[branch_span[0]:branch_span[1]]
    variable = match.group(1)
    notice_match = re.search(r"\b(?:s\.)?notice\s*=\s*" + re.escape(variable) + r"\s*;", branch)
    return_match = re.search(r"\breturn\s*;", branch)
    if not notice_match or not return_match or notice_match.start() > return_match.start():
        return False, "delegated preparation error branch lacks visible notice followed by early return"
    # There must be no additional executable preparation call on the Save As path.
    invocations = list(re.finditer(r"\bprepare_project_home\s*\(", masked))
    if len(invocations) != 1:
        return False, "delegated preparation is invoked outside the exact New-only path"
    helper_ok, helper_detail = helper_preparation_shape(session)
    if not helper_ok:
        return False, helper_detail
    return True, "delegated exact New-only project-home creation occurs before chooser options, handles Err visibly and returns early while Save As destination rules remain separate"


def analyze_direct_new_home_precreation(session, region, region_start):
    """Conservative direct executable-path validation for the New-project correction."""
    if not region:
        return False, "save_dialog is missing"
    region_end = region_start + len(region)
    masked_all = mask_rust(session)
    masked = masked_all[region_start:region_end]
    options_pos = masked.find("let options")
    chooser_pos = masked.find("tx.save_file")
    if options_pos < 0 or chooser_pos < 0:
        return False, "save_dialog chooser construction is not recognizable"
    occurrences = [region_start + match.start() for match in re.finditer(r"\bcreate_dir_all\s*\(", masked)]
    executable = []
    rejected = []
    for absolute in occurrences:
        local = absolute - region_start
        if nested_function_position(masked, local, 0):
            rejected.append((absolute, "nested non-executed function"))
            continue
        executable.append(absolute)
    if not executable:
        return False, "no executable create_dir_all call in save_dialog"
    valid = False
    reasons = []
    for absolute in executable:
        local = absolute - region_start
        if local >= options_pos:
            reasons.append("creation occurs after chooser options construction")
            continue
        open_paren = masked.find("(", local)
        close_paren = matching_delimiter(masked, open_paren, "(", ")")
        if open_paren < 0 or close_paren < 0:
            reasons.append("create_dir_all invocation is malformed")
            continue
        absolute_open = region_start + open_paren
        absolute_close = region_start + close_paren
        argument = session[absolute_open + 1:absolute_close]
        if not destination_is_project_home(masked_all, session, argument, absolute):
            reasons.append("creation destination is not the exact reviewed crate::projects_dir() expression")
            continue
        if not containing_if_new(masked, local, 0, len(masked)):
            reasons.append("creation is not guarded by the New-only execution path")
            continue
        prefix = masked[max(0, local - 160):local]
        err_match = list(re.finditer(r"\bif\s+let\s+Err\s*\(", prefix))
        if not err_match:
            reasons.append("creation error is not handled with if let Err")
            continue
        branch_open = masked.find("{", close_paren)
        if branch_open < 0:
            reasons.append("creation error branch is missing")
            continue
        branch_span = brace_span(masked, branch_open)
        if not branch_span:
            reasons.append("creation error branch is unterminated")
            continue
        branch = masked[branch_span[0]:branch_span[1]]
        notice_match = re.search(r"\b(?:s\.)?notice\s*=", branch)
        return_match = re.search(r"\breturn\s*;", branch)
        if not notice_match or not return_match or notice_match.start() > return_match.start():
            reasons.append("creation error branch lacks visible notice followed by early return")
            continue
        valid = True
    if not valid:
        return False, "; ".join(reasons) if reasons else "no valid precreation call"
    unguarded = [absolute for absolute in executable
                 if not containing_if_new(masked, absolute - region_start, 0, len(masked))]
    if unguarded:
        return False, "Save As path also executes project-home creation"
    dialog = function_region(session, "fn dialog_directory")
    dialog_masked = mask_rust(dialog)
    save_as_shape = ("session_parent" in dialog and "crate::projects_dir" in dialog
                     and re.search(r"\bif\s+new\b", dialog_masked) is not None)
    if not save_as_shape:
        return False, "dialog_directory no longer preserves the New/Save As destination split"
    return True, "Exact-literal New-only project-home creation occurs before chooser options, handles Err visibly and returns early while Save As destination rules remain separate"


def analyze_new_home_precreation(session):
    """Accept either the reviewed direct form or the exact delegated successor form."""
    region = function_region(session, "pub fn save_dialog")
    if not region:
        return False, "save_dialog is missing"
    region_start = session.find(region)
    direct_ok, direct_detail = analyze_direct_new_home_precreation(session, region, region_start)
    if direct_ok:
        return True, direct_detail
    delegated_ok, delegated_detail = delegated_new_preparation(session, region, region_start)
    if delegated_ok:
        return True, delegated_detail
    return False, f"direct form rejected ({direct_detail}); delegated form rejected ({delegated_detail})"




def portable_compile_check(repo, revision):
    """Compile the extracted exact revision on Linux with the locked manifest."""
    with tempfile.TemporaryDirectory(prefix="template-successor-compile-") as tmp:
        archive = subprocess.run(["git", "archive", revision], cwd=repo,
                                 capture_output=True, timeout=30)
        if archive.returncode != 0:
            return False, "git archive of exact full successor revision failed"
        extract = subprocess.run(["tar", "-x", "-C", tmp], input=archive.stdout,
                                 capture_output=True, timeout=30)
        if extract.returncode != 0:
            return False, "exact full successor archive extraction failed"
        rune = Path(tmp) / "experimental" / "rune"
        target = Path(tmp) / "target"
        env = dict(os.environ)
        env["CARGO_TARGET_DIR"] = str(target)
        env.setdefault("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        metadata_command = ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
        try:
            metadata = subprocess.run(metadata_command, cwd=rune, env=env, capture_output=True, text=True, timeout=120)
        except subprocess.TimeoutExpired:
            return False, "portable cargo metadata timed out after 120 seconds before compilation"
        if metadata.returncode != 0:
            tail = "\n".join((metadata.stdout + metadata.stderr).strip().splitlines()[-8:])
            return False, "exact full-revision extraction failed portable cargo metadata resolution before compilation: " + tail.replace("\n", " / ")
        command = ["cargo", "check", "--locked", "--bin", "studio"]
        try:
            result = subprocess.run(command, cwd=rune, env=env, capture_output=True, text=True, timeout=1800)
        except subprocess.TimeoutExpired:
            return False, "portable cargo check timed out after 1800 seconds"
        output = (result.stdout + result.stderr).strip()
        tail = "\n".join(output.splitlines()[-12:])
        first_error = re.search(r"error(?:\[[^\]]+\])?:[^\n]+", output)
        error_summary = (first_error.group(0).strip() + " / ") if first_error else ""
        if result.returncode == 0:
            return True, "cargo metadata resolves and cargo check --locked --bin studio passes on Linux for the exact full extracted successor"
        return False, "cargo metadata resolves, but cargo check --locked --bin studio fails on Linux for the exact full extracted successor: " + error_summary + tail.replace("\n", " / ")


def substantive(value):
    return isinstance(value, str) and bool(value.strip()) and "<" not in value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--portable-compile", action="store_true",
                        help="also compile the exact extracted successor with cargo check --locked --bin studio")
    args = parser.parse_args()
    if not args.evidence.is_file():
        print("ERROR: evidence must be a file", file=sys.stderr)
        return 2
    if not args.repo_root.is_dir():
        print("ERROR: --repo-root must be a directory", file=sys.stderr)
        return 2
    if args.json and args.json.resolve() == args.evidence.resolve():
        print("ERROR: --json must not overwrite input evidence", file=sys.stderr)
        return 2

    checks = []
    ok = True
    data, error = load_json(args.evidence)
    ok &= add(checks, "evidence-json-readable", data is not None,
              "successor evidence JSON is readable" if data is not None else f"successor evidence JSON is unreadable: {error}")
    if not isinstance(data, dict):
        data = {}

    successor = data.get("successor") if isinstance(data.get("successor"), dict) else {}
    revision = successor.get("revision")
    tree = successor.get("tree")
    revision_shape = isinstance(revision, str) and HEX40.fullmatch(revision) is not None
    tree_shape = isinstance(tree, str) and HEX40.fullmatch(tree) is not None
    ok &= add(checks, "successor-identity-shape", revision_shape and tree_shape,
              "successor carries exact lowercase full commit and tree IDs")
    ok &= add(checks, "successor-evidence-reference", substantive(successor.get("evidence")),
              "successor evidence names a substantive integrator/QA evidence reference")

    base = data.get("base") if isinstance(data.get("base"), dict) else {}
    ok &= add(checks, "retained-base-pin", base.get("revision") == BASE_REVISION and base.get("tree") == BASE_TREE,
              "evidence explicitly retains dbef78e2/de43f425 as the superseded input base pending disposition")

    if revision_shape and tree_shape:
        actual_tree = git_stdout(args.repo_root, ["rev-parse", f"{revision}^{{tree}}"])
        ok &= add(checks, "successor-tree-matches-git", actual_tree == tree,
                  "successor revision resolves in git to the declared tree")
        actual_base_tree = git_stdout(args.repo_root, ["rev-parse", f"{BASE_REVISION}^{{tree}}"])
        ok &= add(checks, "base-tree-matches-git", actual_base_tree == BASE_TREE,
                  "retained dbef78e2 base revision resolves to the expected tree")
        ancestor = actual_tree == tree and is_ancestor(args.repo_root, BASE_REVISION, revision)
        ok &= add(checks, "base-ancestor-retained", ancestor,
                  "successor is built over dbef78e2 and retains it as an ancestor")

        session = git_file(args.repo_root, revision, "experimental/rune/src/studio/session.rs")
        ok &= add(checks, "session-source-readable", session is not None,
                  "candidate successor session.rs is readable")
        if args.portable_compile:
            compile_ok, compile_detail = portable_compile_check(args.repo_root, revision)
            ok &= add(checks, "portable-compile", compile_ok, compile_detail)
        if session is not None:
            lines = session.splitlines()
            test_line = next((i for i, line in enumerate(lines) if f"fn {REQUIRED_TEST}" in line), None)
            test_enabled = test_line is not None and test_line > 0 and lines[test_line - 1].strip() == "#[test]"
            ok &= add(checks, "in-place-test-retained", test_enabled,
                      f"#[test] immediately precedes {REQUIRED_TEST}")
            production_session = session.split("#[cfg(test)]", 1)[0]
            precreation_ok, precreation_detail = analyze_new_home_precreation(production_session)
            ok &= add(checks, "new-project-home-precreation-source-effect", precreation_ok,
                      precreation_detail + "; physical rows below still prove runtime behavior")
    else:
        ok &= add(checks, "successor-tree-matches-git", False, "successor revision/tree shape is invalid")
        ok &= add(checks, "base-tree-matches-git", False, "base tree cannot be validated without a valid successor identity")
        ok &= add(checks, "base-ancestor-retained", False, "base ancestry cannot be validated without a valid successor identity")
        ok &= add(checks, "session-source-readable", False, "successor source cannot be read without a valid revision")
        ok &= add(checks, "in-place-test-retained", False, "in-place test cannot be inspected without a valid revision")
        ok &= add(checks, "new-project-home-precreation-source-effect", False, "precreation effect cannot be inspected without a valid revision")

    physical = data.get("physical_matrix") if isinstance(data.get("physical_matrix"), dict) else {}
    missing = sorted(REQUIRED_PHYSICAL_ROWS - set(physical))
    row_shape = not missing
    for key in REQUIRED_PHYSICAL_ROWS & set(physical):
        row = physical.get(key)
        if not isinstance(row, dict) or row.get("status") != "passed" or not substantive(row.get("evidence")):
            row_shape = False
    ok &= add(checks, "physical-matrix-complete", row_shape,
              "all requested Ctrl+N, absent/existing/obstructed home, install-MRU, cancel/no-write, sibling media, Save As, in-place and measured welcome/studio refusal-layout rows pass with substantive evidence"
              if row_shape else "missing or incomplete physical rows: " + (", ".join(missing) if missing else "one or more rows are not passed/substantive"))

    effects = data.get("source_effects") if isinstance(data.get("source_effects"), dict) else {}
    effect_shape = all(substantive(effects.get(key)) for key in ("project_home_precreation", "failure_visible", "save_as_rules_preserved"))
    ok &= add(checks, "source-effect-evidence-shape", effect_shape,
              "evidence explicitly accounts for project-home precreation, visible failure behavior and preserved Save As directory rules")

    report = {
        "schema_version": SCHEMA_VERSION,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "evidence": str(args.evidence),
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
    print("NOTE: this validates successor evidence and static source shape only; it does not execute Windows GUI tests")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
