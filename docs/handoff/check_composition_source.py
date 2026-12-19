"""Statically verify release-critical source effects in a combined 0.9.1 composition.

Python 3.10+. This complements check_composition_manifest.py: the manifest
records integrator evidence, while this checker independently inspects the
candidate git tree for the input pins and release-critical path effects that
must not be lost by merge or cherry-pick mistakes.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

TOOL = "check_composition_source"
HEX40 = re.compile(r"^[0-9a-f]{40}$")
EXPECTED_INPUTS = {
    "rc3-base": "ade891149c697030cdfde09803f814e01df3aea9",
    "rc4-notices": "5d9d135c8208e25f34d82620c402f4c2a929adff",
    "usability-input": "",
    "audio-default": "443e20fd214403cba4f31fed530755ca6edb4dae",
    "template-location": "dbef78e2648715077db70e86d5e25525b2e9f67b",
    "ui-zoom": "cd13478def4e20f13527809556d20b49c7e7984e",
}
REQUIRED_TEST = "open_adopts_save_target_and_saves_in_place"


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def git(repo, args, text=True):
    result = subprocess.run(["git", *args], cwd=repo, capture_output=True, text=text, timeout=10)
    return result


def git_stdout(repo, args):
    result = git(repo, args)
    return result.stdout.strip() if result.returncode == 0 else None


def git_file(repo, revision, path):
    result = git(repo, ["show", f"{revision}:{path}"], text=False)
    if result.returncode != 0:
        return None
    try:
        return result.stdout.decode("utf-8")
    except UnicodeDecodeError:
        return None


def method_region(source, marker):
    start = source.find(marker)
    if start < 0:
        return ""
    end = source.find("\n    }\n", start)
    return source[start:] if end < 0 else source[start:end + len("\n    }\n")]


def function_region(source, marker):
    start = source.find(marker)
    if start < 0:
        return ""
    brace = source.find("{", start)
    if brace < 0:
        return ""
    depth = 0
    for pos in range(brace, len(source)):
        if source[pos] == "{":
            depth += 1
        elif source[pos] == "}":
            depth -= 1
            if depth == 0:
                return source[start:pos + 1]
    return source[start:]


def portable_documents_shape(studio):
    region = function_region(studio, "fn documents_dir()")
    return bool(region) and "directories::UserDirs::new()" in region and "document_dir()" in region \
        and 'std::env::var_os("USERPROFILE")' not in region and 'std::env::var_os("HOME")' not in region \
        and ".or_else" not in region


def successor_preparation_shape(session):
    helper = function_region(session, "fn prepare_project_home")
    if not helper or "create_dir_all" not in helper or "cannot create the project home" not in helper \
            or "free the path or fix its permissions, then try again" not in helper:
        return False
    production = session.split("#[cfg(test)]", 1)[0]
    return "prepare_project_home(&crate::projects_dir())" in production and "s.notice = msg;" in production


def bounded_welcome_notice_shape(welcome):
    return "fn wrap_notice" in welcome and 'key("welcome-notice")' in welcome


def welcome_union_layout_shape(welcome):
    if not welcome.strip():
        return False
    production = welcome.split("#[cfg(test)]", 1)[0]
    layout = function_region(production, "fn recovery_layout")
    view = function_region(production, "pub fn view")

    def scaled_number(pattern, text):
        match = re.search(pattern, text)
        return float(match.group(1)) if match else None

    card_y = scaled_number(r"let\s+y_card\s*=\s*([0-9]+(?:\.[0-9]*)?)\s*\*\s*u", layout)
    notice_y = scaled_number(r"band\.absolute\(margin,\s*([0-9]+(?:\.[0-9]*)?)\s*\*\s*u\)", view)
    notice_h = scaled_number(r"\.size\(band_w,\s*([0-9]+(?:\.[0-9]*)?)\s*\*\s*u\)", view)
    fixed_overlap = False
    if card_y is not None and notice_y is not None and notice_h is not None:
        # The smallest recovery card is 56u; larger multi-row cards only make
        # a fixed overlap worse. If either side uses a computed notice-aware
        # position rather than these fixed constants, runtime geometry rather
        # than this static prefilter remains authoritative.
        card_h = 56. if re.search(r"56\.\s*\*\s*u", layout) else 56.
        fixed_overlap = card_y < notice_y + notice_h and notice_y < card_y + card_h
    compact_production = re.sub(r"\s+", " ", production)
    forced_overlap = re.search(r"region_bottom\s*=.*\.max\(top\s*\+\s*120\.\s*\*\s*u\)", compact_production) is not None
    # A modal/reflowed successor may legitimately rename or remove the helper
    # functions. This prefilter is intentionally negative-only for those
    # alternatives: reject the confirmed bad geometry when recognizable, but do
    # not reject a redesign solely because the old helper names are gone.
    return not fixed_overlap and not forced_overlap


def welcome_recovery_usable_surface_shape(welcome):
    if not welcome.strip():
        return False
    production = welcome.split("#[cfg(test)]", 1)[0]
    compact = re.sub(r"\s+", " ", production)
    exact_zero_cap = re.search(
        r"let\s+cap\s*=\s*\(\s*h\s*-\s*250\.\s*\*\s*u\s*-\s*18\.\s*\*\s*u\s*-\s*8\.\s*\*\s*u\s*-\s*y_card\s*\)\s*\.max\s*\(\s*0\.\s*\)",
        compact,
    ) is not None
    interior_pos = compact.find("card = card.child(interior.absolute(0., 0.));")
    dismiss_pos = compact.find("welcome-recovery-dismiss", interior_pos if interior_pos >= 0 else 0)
    fixed_dismiss_outside_scroll = interior_pos >= 0 and dismiss_pos > interior_pos
    # Same admission principle as above: the exact cap-only defect is rejected
    # even if the helper is renamed, while a structurally different modal or
    # reflowed surface is admitted for physical evidence rather than rejected
    # for missing legacy helper names.
    return not (exact_zero_cap and fixed_dismiss_outside_scroll)


def welcome_test_hygiene_shape(welcome):
    return "zz_zoom_probe_throwaway" not in welcome and "PROBE zoom-input" not in welcome


def welcome_recovery_space_capture_shape(studio, welcome):
    """Whether plain Space can reach focused controls in the recovery modal.

    The negative runtime defect is `studio_key_capture` consuming Space as a
    transport shortcut before focused modal controls see it. Accept either the
    concise `!w.offers().is_empty()` guard or the equivalent raw recovery +
    non-dismissed predicate inside that capture function. This intentionally
    checks only the capture exemption; keyboard runtime evidence remains
    mandatory.
    """
    if not studio.strip() or not welcome.strip() or "welcome-recovery" not in welcome:
        return False
    # `studio.rs` may contain early cfg(test) helper imports, so unlike
    # module-scoped welcome/session sources a split at the first cfg(test) can
    # truncate production entry-point code. Use the full file; the exact guard
    # is confined to the named capture function either way.
    capture = function_region(studio, "fn studio_key_capture")
    if not capture:
        capture = function_region(studio, "pub(crate) fn studio_key_capture")
    if not capture or "s.welcome" not in capture:
        return False
    offers_guard = "!w.offers().is_empty()" in capture
    raw_guard = "!w.recovery.is_empty()" in capture and "!w.recovery_dismissed" in capture
    return offers_guard or raw_guard


def welcome_recovery_strip_shape(welcome):
    if not welcome.strip():
        return False
    production = welcome.split("#[cfg(test)]", 1)[0]
    layout = function_region(production, "fn recovery_layout")
    view = function_region(production, "pub fn view")
    compact_view = re.sub(r"\s+", " ", view)
    exact_unbounded_signature = re.search(
        r"fn\s+recovery_layout\s*\(\s*count\s*:\s*usize\s*,\s*y_card\s*:\s*f32\s*,\s*u\s*:\s*f32\s*\)",
        production,
    ) is not None
    content_height_only = "count.min(4)" in layout and "strip_y" not in layout and re.search(r"h\s*:", layout) is None
    direct_card_height = re.search(r"\.size\s*\(\s*card_w\s*,\s*recovery_card_h\s*\)", compact_view) is not None
    exact_unbounded_recovery_card = exact_unbounded_signature and content_height_only and direct_card_height
    # The exact 7d8cb2f9 shape remains rejected. A modal/reflowed successor
    # without these legacy helpers is not rejected by name alone; runtime
    # geometry and operability evidence remain authoritative.
    return not exact_unbounded_recovery_card


def device_memory_semantics_shape(settings):
    retry = function_region(settings, "fn retry")
    remembered_optional = re.search(r"let\s+request\s*=\s*remembered\.then\s*\(", retry) is not None
    fallback_markers = ("AudioSettings::default", "Default::default", "unwrap_or", "or_else", "if remembered", "match remembered")
    no_memory_retry_is_silent = (remembered_optional and "configure_output(request)" in retry
                                 and not any(marker in retry for marker in fallback_markers))

    plain_default_ignores_name = False
    plain = re.search(r"let\s+plain_default\s*=\s*(.*?);", retry + settings, re.S)
    if plain:
        expr = plain.group(1)
        plain_default_ignores_name = ("device_id.is_none" in expr and "sample_rate.is_none" in expr
                                      and "buffer_size.is_none" in expr and "device_name.is_none" not in expr)

    resolve = function_region(settings, "fn resolve")
    guard = re.search(r"let\s+Some\(id\)\s*=\s*self\.sel_id\.clone\(\)\s*else", resolve)
    name_pos = resolve.find("sel_name")
    name_only_memory_early_return = bool(resolve) and guard is not None and (name_pos < 0 or guard.start() < name_pos)

    return not (no_memory_retry_is_silent or plain_default_ignores_name or name_only_memory_early_return)


def opens_selected_checkpoint(content):
    if content is None:
        return False

    def mask_rust(text):
        chars = list(text)
        i = 0
        while i < len(text):
            if text.startswith("//", i):
                end = text.find("\n", i)
                end = len(text) if end < 0 else end
                for pos in range(i, end):
                    chars[pos] = " "
                i = end
                continue
            if text.startswith("/*", i):
                depth = 1
                end = i + 2
                while end < len(text) and depth:
                    if text.startswith("/*", end):
                        depth += 1
                        end += 2
                    elif text.startswith("*/", end):
                        depth -= 1
                        end += 2
                    else:
                        end += 1
                for pos in range(i, min(end, len(text))):
                    if chars[pos] != "\n":
                        chars[pos] = " "
                i = end
                continue
            if text[i] == "'":
                end = None
                if i + 2 < len(text) and text[i + 2] == "'":
                    end = i + 3
                elif i + 1 < len(text) and text[i + 1] == "\\":
                    limit = min(len(text), i + 18)
                    for pos in range(i + 2, limit):
                        if text[pos] == "'":
                            end = pos + 1
                            break
                if end is not None:
                    for pos in range(i, end):
                        if chars[pos] != "\n":
                            chars[pos] = " "
                    i = end
                    continue
            raw = re.match(r"(?:b)?r(#+)?\"", text[i:])
            if raw:
                hashes = raw.group(1) or ""
                terminator = "\"" + hashes
                end = text.find(terminator, i + len(raw.group(0)))
                end = len(text) if end < 0 else end + len(terminator)
                for pos in range(i, end):
                    if chars[pos] != "\n":
                        chars[pos] = " "
                i = end
                continue
            if text[i] == '"':
                end = i + 1
                while end < len(text):
                    if text[end] == "\\":
                        end += 2
                    elif text[end] == '"':
                        end += 1
                        break
                    else:
                        end += 1
                for pos in range(i, min(end, len(text))):
                    if chars[pos] != "\n":
                        chars[pos] = " "
                i = end
                continue
            i += 1
        return "".join(chars)

    text = mask_rust(content)

    blocks = []
    stack = []
    for pos, char in enumerate(text):
        if char == "{":
            stack.append(pos)
        elif char == "}" and stack:
            blocks.append((stack.pop(), pos))
    brace_end = dict(blocks)

    def innermost_block_end(pos):
        containing = [(start, end) for start, end in blocks if start < pos < end]
        return min((end for _, end in containing), default=len(text))

    def find_top_level(start, targets, stop_close=False):
        round_depth = square_depth = brace_depth = 0
        for pos in range(start, len(text)):
            char = text[pos]
            if round_depth == square_depth == brace_depth == 0 and char in targets:
                return pos
            if stop_close and round_depth == square_depth == brace_depth == 0 and char == ")":
                return pos
            if char in "([":
                if char == "(":
                    round_depth += 1
                else:
                    square_depth += 1
            elif char == "{":
                brace_depth += 1
            elif char == ")":
                round_depth = max(0, round_depth - 1)
            elif char == "]":
                square_depth = max(0, square_depth - 1)
            elif char == "}":
                brace_depth = max(0, brace_depth - 1)
        return None

    bindings = []
    patterns = (
        (re.compile(r"\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"), "let"),
        (re.compile(r"\bif\s+let\s+Some\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)\s*=\s*"), "if-let"),
    )
    for pattern, kind in patterns:
        for match in pattern.finditer(text):
            rhs_start = match.end()
            if kind == "let":
                end = find_top_level(rhs_start, {";"})
                if end is None:
                    continue
                scope_start = end + 1
                scope_end = innermost_block_end(end)
            else:
                end = find_top_level(rhs_start, {"{"})
                if end is None or text[end] != "{":
                    continue
                scope_start = end + 1
                scope_end = brace_end.get(end, len(text))
            bindings.append({
                "name": match.group(1),
                "rhs": text[rhs_start:end],
                "pos": match.start(),
                "rhs_pos": rhs_start,
                "scope_start": scope_start,
                "scope_end": scope_end,
            })

    def encloses_all(expr, prefix):
        opening = len(prefix)
        if not expr.startswith(prefix + "(") or not expr.endswith(")"):
            return False
        depth = 0
        for pos in range(opening, len(expr)):
            char = expr[pos]
            if char == "(":
                depth += 1
            elif char == ")":
                depth -= 1
                if depth == 0 and pos != len(expr) - 1:
                    return False
        return depth == 0

    def strip_method(expr, name):
        marker = "." + name + "("
        start = expr.rfind(marker)
        if start < 0:
            return expr
        opening = start + len(marker) - 1
        depth = 0
        for pos in range(opening, len(expr)):
            if expr[pos] == "(":
                depth += 1
            elif expr[pos] == ")":
                depth -= 1
                if depth == 0:
                    return expr[:start] if pos == len(expr) - 1 else expr
        return expr

    def normalize(expr):
        compact = re.sub(r"\s+", "", expr)
        changed = True
        while changed:
            changed = False
            if compact.endswith("?"):
                compact = compact[:-1]
                changed = True
            for method in ("clone", "as_ref", "to_path_buf", "unwrap", "expect"):
                stripped = strip_method(compact, method)
                if stripped != compact:
                    compact = stripped
                    changed = True
            if encloses_all(compact, ""):
                compact = compact[1:-1]
                changed = True
            for prefix in ("Some", "PathBuf::from"):
                if encloses_all(compact, prefix):
                    compact = compact[len(prefix) + 1:-1]
                    changed = True
        return compact

    def exact_recent_candidate_call(compact):
        match = re.match(r"(?:[A-Za-z_][A-Za-z0-9_]*::)*recent_candidate\(", compact)
        if not match:
            return False
        depth = 0
        for pos in range(match.end() - 1, len(compact)):
            if compact[pos] == "(":
                depth += 1
            elif compact[pos] == ")":
                depth -= 1
                if depth == 0:
                    return pos == len(compact) - 1
        return False

    def checkpoint_expr(expr):
        compact = normalize(expr)
        mapped_checkpoint = re.fullmatch(
            r".*\.map\(\|[^|]*\|.*\.checkpoint(?:\.clone\(\)|\.as_ref\(\)|\.to_path_buf\(\))?\)",
            compact,
        ) is not None
        return (exact_recent_candidate_call(compact)
                or re.fullmatch(r".+\.checkpoint", compact) is not None
                or mapped_checkpoint)

    def visible_binding(name, pos):
        candidates = [
            binding for binding in bindings
            if binding["name"] == name
            and binding["pos"] < pos
            and binding["scope_start"] <= pos < binding["scope_end"]
        ]
        return max(candidates, key=lambda binding: binding["pos"], default=None)

    def binding_checkpoint_provenance(binding, seen):
        key = (binding["pos"], binding["name"])
        if key in seen:
            return False
        compact = normalize(binding["rhs"])
        if checkpoint_expr(compact):
            return True
        if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", compact):
            source = visible_binding(compact, binding["rhs_pos"])
            return source is not None and binding_checkpoint_provenance(source, seen | {key})
        return False

    def open_argument(pos):
        round_depth = square_depth = brace_depth = 0
        for end in range(pos, len(text)):
            char = text[end]
            if round_depth == square_depth == brace_depth == 0 and char in ",)":
                return text[pos:end]
            if char == "(":
                round_depth += 1
            elif char == "[":
                square_depth += 1
            elif char == "{":
                brace_depth += 1
            elif char == ")":
                round_depth = max(0, round_depth - 1)
            elif char == "]":
                square_depth = max(0, square_depth - 1)
            elif char == "}":
                brace_depth = max(0, brace_depth - 1)
        return None

    for match in re.finditer(r"Transition::Open\s*\(", text):
        argument = open_argument(match.end())
        if argument is None:
            continue
        compact = normalize(argument)
        if checkpoint_expr(compact):
            return True
        if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", compact):
            binding = visible_binding(compact, match.start())
            if binding is not None and binding_checkpoint_provenance(binding, set()):
                return True
    return False


def is_ancestor(repo, ancestor, descendant):
    return git(repo, ["merge-base", "--is-ancestor", ancestor, descendant]).returncode == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument("--candidate-revision", required=True)
    parser.add_argument("--expected-usability-input", required=True)
    parser.add_argument("--expected-template-location-input")
    parser.add_argument("--expected-device-memory-input")
    parser.add_argument("--expected-menu-hint-input")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if not args.repo_root.is_dir():
        print("ERROR: --repo-root must be a directory", file=sys.stderr)
        return 2
    candidate = args.candidate_revision.lower()
    expected_usability = args.expected_usability_input.lower()
    expected_template = (args.expected_template_location_input or "").lower() or None
    expected_device_memory = (args.expected_device_memory_input or "").lower() or None
    expected_menu_hint = (args.expected_menu_hint_input or "").lower() or None
    if not HEX40.fullmatch(candidate) or not HEX40.fullmatch(expected_usability):
        print("ERROR: candidate and usability successor input revisions must be full lowercase hexadecimal commits", file=sys.stderr)
        return 2
    if expected_template and HEX40.fullmatch(expected_template) is None:
        print("ERROR: template-location successor input revision must be a full lowercase hexadecimal commit", file=sys.stderr)
        return 2
    for label, value in (("device-memory", expected_device_memory), ("menu-hint", expected_menu_hint)):
        if value and HEX40.fullmatch(value) is None:
            print(f"ERROR: {label} successor input revision must be a full lowercase hexadecimal commit", file=sys.stderr)
            return 2

    checks = []
    ok = True
    tree = git_stdout(args.repo_root, ["rev-parse", f"{candidate}^{{tree}}"])
    ok &= add(checks, "candidate-revision-readable", tree is not None,
              f"candidate revision resolves to tree {tree}" if tree else "candidate revision does not resolve in repo")

    inputs = dict(EXPECTED_INPUTS)
    inputs["usability-input"] = expected_usability
    if expected_template:
        inputs["template-location"] = expected_template
    if expected_device_memory:
        inputs["device-memory"] = expected_device_memory
    if expected_menu_hint:
        inputs["menu-hint-align"] = expected_menu_hint
    for ident, revision in inputs.items():
        present = git_stdout(args.repo_root, ["rev-parse", f"{revision}^{{commit}}"]) is not None
        ancestor = present and tree is not None and is_ancestor(args.repo_root, revision, candidate)
        relation = "ancestor" if ancestor else "non-ancestor/cherry-picked"
        ok &= add(checks, f"input-tip-readable-{ident}", present,
                  f"{ident} input {revision} is readable ({relation}); path effects below prove inclusion" if present else f"{ident} input {revision} is missing")

    package = git_file(args.repo_root, candidate, "scripts/package.ps1")
    readme_template = git_file(args.repo_root, candidate, "scripts/package-readme.md")
    ok &= add(checks, "readme-script-present", package is not None and readme_template is not None,
              "README generation script and template are present")
    if package is not None and readme_template is not None:
        branch_free = "@BRANCH@" not in package and "@BRANCH@" not in readme_template and "--abbrev-ref" not in package
        ok &= add(checks, "readme-branch-independent", branch_free,
                  "README provenance does not render checkout-local branch state")
        commit_date = git_stdout(args.repo_root, ["show", "-s", "--format=%cI", candidate])
        if tree and commit_date:
            rendered = (readme_template.replace("@REVISION@", candidate).replace("@TREE@", tree)
                        .replace("@DATE@", commit_date).replace("@VARIANT@", "release"))
            payload = rendered.encode("utf-8")
            digest = hashlib.sha256(payload).hexdigest()
            reproducible = "@BRANCH@" not in rendered and not re.search(r"@[A-Z]+@", rendered)
            ok &= add(checks, "readme-lf-model-render", reproducible,
                      f"LF README model renders without placeholders: {len(payload)} bytes sha256 {digest}")

    session = git_file(args.repo_root, candidate, "experimental/rune/src/studio/session.rs")
    studio = git_file(args.repo_root, candidate, "experimental/rune/src/bin/studio.rs")
    audio = git_file(args.repo_root, candidate, "experimental/rune/src/controller/audio.rs")
    score = git_file(args.repo_root, candidate, "experimental/rune/src/studio/score.rs")
    layout = git_file(args.repo_root, candidate, "experimental/rune/src/studio/layout.rs")
    settings = git_file(args.repo_root, candidate, "experimental/rune/src/studio/settings.rs")
    menus = git_file(args.repo_root, candidate, "experimental/rune/src/studio/menus.rs")
    mixer = git_file(args.repo_root, candidate, "experimental/rune/src/bin/mixer.rs")
    welcome = git_file(args.repo_root, candidate, "experimental/rune/src/studio/welcome.rs")
    controller_recovery = git_file(args.repo_root, candidate, "experimental/rune/src/controller/recovery.rs")
    rune_manifest = git_file(args.repo_root, candidate, "experimental/rune/Cargo.toml")
    rune_lock = git_file(args.repo_root, candidate, "experimental/rune/Cargo.lock")
    for name, content in (("session", session), ("studio", studio), ("audio", audio), ("score", score), ("layout", layout), ("menus", menus), ("mixer", mixer), ("welcome", welcome)):
        ok &= add(checks, f"source-file-{name}", content is not None, f"{name} source file is readable at candidate")

    if session is not None:
        lines = session.splitlines()
        test_line = next((i for i, line in enumerate(lines) if f"fn {REQUIRED_TEST}" in line), None)
        test_enabled = test_line is not None and test_line > 0 and lines[test_line - 1].strip() == "#[test]"
        ok &= add(checks, "template-in-place-save-test-enabled", test_enabled,
                  f"#[test] immediately precedes {REQUIRED_TEST}")
        production_session = session.split("#[cfg(test)]", 1)[0]
        production_lines = production_session.splitlines()
        recents_sites = sum(
            1 for index, line in enumerate(production_lines)
            if "save_as_verified(&path)" in line
            and any("recents.record(&path)" in following for following in production_lines[index:index + 10])
        )
        ok &= add(checks, "save-as-recents-effects", recents_sites >= 2,
                  f"session records recents in {recents_sites} verified Save As success paths")
        ok &= add(checks, "template-location-dialog-effect", "fn dialog_directory(new: bool" in session,
                  "template-location dialog directory correction is present")
    if expected_template and expected_template != EXPECTED_INPUTS["template-location"]:
        successor_effects = (studio is not None and session is not None and welcome is not None
                             and rune_manifest is not None and rune_lock is not None
                             and portable_documents_shape(studio)
                             and successor_preparation_shape(session)
                             and bounded_welcome_notice_shape(welcome)
                             and 'directories = "=6.0.0"' in rune_manifest
                             and 'name = "directories"' in rune_lock)
        ok &= add(checks, "template-location-successor-effects", successor_effects,
                  "portable platform Documents resolution without phantom USERPROFILE/HOME fallback, owner-required visible retry guidance/precreation, bounded Welcome notice wrap, and exact directories dependency/lock effects are present")
    if studio is not None:
        ok &= add(checks, "usability-recovery-invalidation-effect", 'invalidate_memos_by_prefix("welcome-screen")' in studio,
                  "Usability recovery scan invalidates the memoized welcome screen")
    if welcome is not None:
        scan_region = method_region(welcome, "pub fn scan_recovery")
        legacy_scan = '.contains(".rune_")' in scan_region and '.ends_with(".rizz")' in scan_region
        legacy_selection = ".or(scanned)" in welcome or ("w.recovery" in welcome and "welcome-recover" in welcome)
        recency_metadata = "modified()" in scan_region or "mtime" in scan_region.lower()
        lowered_scan = scan_region.lower()
        direct_newest = recency_metadata and re.search(
            r"(?:mtime|modified|time|timestamp)[^;\n]{0,80}>\s*(?:newest|latest|best)"
            r"|(?:newest|latest|best)[^;\n]{0,80}<\s*(?:mtime|modified|time|timestamp)",
            lowered_scan,
        ) is not None
        legacy_ordering = direct_newest or any(token in scan_region for token in ("sort_by", "sort_unstable", "max_by"))
        controller_parser = (controller_recovery is not None
                             and all(token in controller_recovery for token in (
                                 "fn checkpoint_parts", "pub fn recent_offers", "newest_edit",
                                 "sort_unstable_by", "read_preserving", "modified", "generation")))
        uses_controller_selector = controller_parser and any(
            content is not None and ("recent_offers" in content or "recent_candidate" in content)
            for content in (welcome, studio)
        )
        integrated_flow = uses_controller_selector and any(
            opens_selected_checkpoint(content) for content in (welcome, studio)
        )
        scan_effect = legacy_scan or integrated_flow
        ordering_effect = (integrated_flow or (legacy_scan and recency_metadata and legacy_ordering))
        selection_effect = integrated_flow or legacy_selection
        ok &= add(checks, "usability-cross-project-recovery-scan", scan_effect,
                  "cross-project recovery discovery is present either through the integrated controller selector or a welcome-side scan")
        ok &= add(checks, "usability-cross-project-recovery-selection", selection_effect,
                  "the recovery surface uses the integrated selected-path flow or consumes scanned cross-project checkpoints")
        ok &= add(checks, "usability-checkpoint-recency-ordering-mechanism", scan_effect and ordering_effect,
                  "checkpoint discovery uses verified parsing plus generation/mtime ordering in the integrated controller flow, or explicit recency ordering in a welcome-side implementation, rather than directory enumeration; runtime QA remains authoritative for newest/intended selection")
    if audio is not None and score is not None and mixer is not None:
        audio_effect = "fn start_recovering" in audio and "Audio::start_recovering" in audio
        null_guard = all('RIZZ_AUDIO' in content and 'cfg!(test)' in content for content in (score, mixer))
        ok &= add(checks, "audio-default-effects", audio_effect and null_guard,
                  "silent-boot audio fallback and hermetic RIZZ_AUDIO guard effects are present in Studio and mixer entry points")
    if layout is not None and studio is not None:
        zoom_effect = "pub ui_zoom" in layout and "cx.zoom(s.ui_zoom)" in studio
        ok &= add(checks, "ui-zoom-effects", zoom_effect,
                  "UI zoom layout persistence and application effects are present")
    if expected_device_memory:
        memory_shape = (layout is not None and settings is not None and studio is not None
                        and "audio_device_id" in layout and "audio_device_name" in layout
                        and "audio_sample_rate" in layout and "audio_buffer_size" in layout
                        and "configure_output" in studio and "audio_device_id" in settings
                        and "audio_device_name" in settings)
        semantic_shape = memory_shape and device_memory_semantics_shape(settings)
        ok &= add(checks, "device-memory-source-effects", semantic_shape,
                  "remembered output identity/rate/buffer fields, boot reconfiguration and Settings persistence hooks are present, and the known c598ce86 no-memory-silent-Retry/nameless-plain-default/name-only-early-return defect shapes are absent; runtime evidence remains mandatory")
    if expected_menu_hint:
        hint_shape = (menus is not None and "fn hint_layout" in menus and "item.shortcut" in menus
                      and "every_menu_label_fits_before_its_shortcut_column" in menus)
        ok &= add(checks, "menu-hint-source-effects", hint_shape,
                  "menu shortcut hint layout correction and label-budget regression test are present; physical spacing/activation evidence remains mandatory")
    if expected_usability and expected_template and welcome is not None:
        union_shape = welcome_union_layout_shape(welcome)
        ok &= add(checks, "welcome-manual-union-layout-effects", union_shape,
                  "the confirmed fixed-coordinate Welcome notice/recovery overlap and hard compact-column bottom-strip overlap shape are absent; physical viewport evidence remains mandatory")
        strip_shape = welcome_recovery_strip_shape(welcome)
        ok &= add(checks, "welcome-recovery-bottom-strip-effects", strip_shape,
                  "the recovery card must not use the exact 7d8cb2f9 purely content-derived height detached from the bottom strip; bounded/scrolled/modal alternatives still require physical viewport evidence")
        usable_surface_shape = welcome_recovery_usable_surface_shape(welcome)
        ok &= add(checks, "welcome-recovery-usable-surface", usable_surface_shape,
                  "the exact 0419f27b zero-cap plus fixed-dismiss-outside-scroll shape can collapse recovery to a clipped sliver at compact/zoomed viewports; modal/reflow/compact alternatives require physical viewport evidence")
        hygiene_shape = welcome_test_hygiene_shape(welcome)
        ok &= add(checks, "welcome-test-hygiene", hygiene_shape,
                  "final Welcome source must not carry committed non-asserting throwaway probe instrumentation such as zz_zoom_probe_throwaway")
        if studio is not None:
            space_capture_shape = welcome_recovery_space_capture_shape(studio, welcome)
            ok &= add(checks, "welcome-recovery-space-capture-effect", space_capture_shape,
                      "studio_key_capture exempts the active Welcome recovery modal from the plain-Space transport shortcut so focused Recover/dismiss controls can receive Space; physical keyboard evidence remains mandatory")
    if menus is not None:
        ok &= add(checks, "collect-save-menu-effect", "collect-save" in menus,
                  "Collect and save menu registration is present")

    report = {
        "schema_version": 2,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "candidate_revision": candidate,
        "candidate_tree": tree,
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
    print(f"composition-source: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
