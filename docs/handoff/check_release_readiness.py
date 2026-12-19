"""Validate and render a machine-readable RizzDAW release-readiness manifest.

Python 3.10+. The JSON manifest is the editable source of truth; the Markdown
summary is generated so the human-readable report cannot drift from it.
"""

import argparse
from collections import Counter
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import sys


STATES = {
    "pending", "in_progress", "passed", "failed", "blocked",
    "explicitly_deferred",
}
GATE_TYPES = {"existing_gate", "recommendation", "informational"}
EVIDENCE_TYPES = {"local", "reported", "repository", "artifact"}
REQUIRED_TOP_LEVEL = {
    "schema_version", "release", "ownership", "source_inputs", "artifacts",
    "artifact_requirements", "verification_requirements", "dependencies",
    "known_defects", "deferred_features", "release_blockers",
    "forge_vst3_distribution",
}
ITEM_SECTIONS = (
    "artifact_requirements", "verification_requirements", "dependencies",
    "known_defects", "deferred_features", "release_blockers",
)


def fail(errors, path, message):
    errors.append(f"{path}: {message}")


def validate_evidence(value, path, errors):
    if not isinstance(value, list):
        fail(errors, path, "evidence must be a list")
        return
    for index, item in enumerate(value):
        here = f"{path}[{index}]"
        if not isinstance(item, dict):
            fail(errors, here, "evidence entry must be an object")
            continue
        for field in ("label", "type"):
            if not isinstance(item.get(field), str) or not item[field].strip():
                fail(errors, here, f"missing nonempty {field}")
        if item.get("type") not in EVIDENCE_TYPES:
            fail(errors, here, f"type must be one of {sorted(EVIDENCE_TYPES)}")
        if not any(isinstance(item.get(field), str) and item[field].strip()
                   for field in ("url", "path", "reference")):
            fail(errors, here, "needs a url, path or reference")


def validate_status(value, path, errors):
    if value not in STATES:
        fail(errors, path, f"status must be one of {sorted(STATES)}")


def validate_gate_type(value, path, errors):
    if value not in GATE_TYPES:
        fail(errors, path, f"gate_type must be one of {sorted(GATE_TYPES)}")


def validate_item(item, path, errors, gate_required=True):
    if not isinstance(item, dict):
        fail(errors, path, "item must be an object")
        return
    for field in ("id", "title", "status", "owner"):
        if not isinstance(item.get(field), str) or not item[field].strip():
            fail(errors, path, f"missing nonempty {field}")
    validate_status(item.get("status"), path + ".status", errors)
    if gate_required:
        validate_gate_type(item.get("gate_type"), path + ".gate_type", errors)
    validate_evidence(item.get("evidence"), path + ".evidence", errors)
    if item.get("status") == "passed" and not item.get("evidence"):
        fail(errors, path, "passed items require evidence")


def validate_evidence_paths(manifest, root):
    errors = []

    def visit(value, path):
        if isinstance(value, dict):
            evidence = value.get("evidence")
            if isinstance(evidence, list):
                for index, item in enumerate(evidence):
                    if not isinstance(item, dict) or not isinstance(item.get("path"), str):
                        continue
                    rel = item["path"]
                    here = f"{path}.evidence[{index}].path"
                    pure = PurePosixPath(rel)
                    windows = PureWindowsPath(rel)
                    if (pure.is_absolute() or windows.is_absolute() or windows.drive
                            or "\\" in rel or ".." in pure.parts):
                        fail(errors, here, "repository evidence path must stay inside the repository")
                        continue
                    candidate = root / Path(*pure.parts)
                    if not candidate.exists():
                        fail(errors, here, f"referenced path does not exist: {rel}")
                    elif candidate.is_symlink() and not candidate.resolve().is_relative_to(root.resolve()):
                        fail(errors, here, f"repository evidence symlink escapes the repository: {rel}")
            for key, child in value.items():
                if key != "evidence":
                    visit(child, f"{path}.{key}")
        elif isinstance(value, list):
            for index, child in enumerate(value):
                visit(child, f"{path}[{index}]")

    visit(manifest, "root")
    return errors


def validate_manifest(manifest):
    errors = []
    if not isinstance(manifest, dict):
        return ["root: manifest must be an object"]
    missing = sorted(REQUIRED_TOP_LEVEL - set(manifest))
    if missing:
        fail(errors, "root", "missing sections: " + ", ".join(missing))
    if manifest.get("schema_version") != 1:
        fail(errors, "schema_version", "must be 1")

    release = manifest.get("release")
    if not isinstance(release, dict):
        fail(errors, "release", "must be an object")
    else:
        for field in ("version", "status", "generated_utc", "baseline_version",
                      "baseline_revision"):
            if not isinstance(release.get(field), str) or not release[field].strip():
                fail(errors, "release." + field, "missing nonempty string")
        validate_status(release.get("status"), "release.status", errors)
        if "candidate_source_revision" not in release:
            fail(errors, "release.candidate_source_revision", "field is required; use null until selected")
        if not isinstance(release.get("supported_operating_systems"), list):
            fail(errors, "release.supported_operating_systems", "must be a list")
        if not isinstance(release.get("build_toolchain"), list):
            fail(errors, "release.build_toolchain", "must be a list")

    if not isinstance(manifest.get("ownership"), list) or not manifest.get("ownership"):
        fail(errors, "ownership", "must be a nonempty list")
    else:
        for index, owner in enumerate(manifest["ownership"]):
            path = f"ownership[{index}]"
            if not isinstance(owner, dict):
                fail(errors, path, "owner must be an object")
                continue
            for field in ("role", "status", "responsibilities"):
                if field not in owner:
                    fail(errors, path, f"missing {field}")
            if not isinstance(owner.get("responsibilities"), list):
                fail(errors, path + ".responsibilities", "must be a list")
            validate_evidence(owner.get("evidence"), path + ".evidence", errors)

    for section in ("source_inputs", "artifacts"):
        if not isinstance(manifest.get(section), list):
            fail(errors, section, "must be a list")
            continue
        seen = set()
        for index, item in enumerate(manifest[section]):
            path = f"{section}[{index}]"
            validate_item(item, path, errors, gate_required=False)
            if isinstance(item, dict):
                ident = item.get("id")
                if ident in seen:
                    fail(errors, path, f"duplicate id {ident!r}")
                seen.add(ident)

    for section in ITEM_SECTIONS:
        if not isinstance(manifest.get(section), list):
            fail(errors, section, "must be a list")
            continue
        seen = set()
        for index, item in enumerate(manifest[section]):
            path = f"{section}[{index}]"
            validate_item(item, path, errors)
            if isinstance(item, dict):
                ident = item.get("id")
                if ident in seen:
                    fail(errors, path, f"duplicate id {ident!r}")
                seen.add(ident)

    forge = manifest.get("forge_vst3_distribution")
    if not isinstance(forge, dict):
        fail(errors, "forge_vst3_distribution", "must be an object")
    else:
        validate_status(forge.get("status"), "forge_vst3_distribution.status", errors)
        if not isinstance(forge.get("release_dependency"), bool):
            fail(errors, "forge_vst3_distribution.release_dependency", "must be boolean")
        if not isinstance(forge.get("requirements"), list):
            fail(errors, "forge_vst3_distribution.requirements", "must be a list")
        else:
            for index, item in enumerate(forge["requirements"]):
                validate_item(item, f"forge_vst3_distribution.requirements[{index}]", errors)

    if release and release.get("candidate_source_revision") is None:
        blockers = manifest.get("release_blockers") or []
        if not any(isinstance(item, dict) and item.get("id") == "candidate-not-selected"
                   for item in blockers):
            fail(errors, "release_blockers", "candidate-not-selected blocker is required while candidate_source_revision is null")
    return errors


def cell(value):
    if value is None:
        return "—"
    if isinstance(value, bool):
        return "yes" if value else "no"
    if isinstance(value, list):
        return "<br>".join(cell(item) for item in value)
    text = str(value).replace("\n", "<br>")
    return text.replace("|", "\\|") or "—"


def evidence_text(items):
    rendered = []
    for item in items or []:
        label = item.get("label", "evidence")
        if item.get("url"):
            rendered.append(f"[{label}]({item['url']})")
        elif item.get("path"):
            rendered.append(f"`{item['path']}`")
        else:
            rendered.append(item.get("reference", label))
    return "<br>".join(rendered) or "—"


def table(headers, rows):
    lines = ["| " + " | ".join(headers) + " |",
             "| " + " | ".join("---" for _ in headers) + " |"]
    for row in rows:
        lines.append("| " + " | ".join(cell(value) for value in row) + " |")
    return "\n".join(lines)


def item_rows(items, extra=(), include_gate=True):
    rows = []
    for item in items:
        row = [item.get("id"), item.get("title")]
        if include_gate:
            row.append(item.get("gate_type"))
        row.extend((item.get("status"), item.get("owner")))
        row.extend(item.get(field) for field in extra)
        row.append(evidence_text(item.get("evidence")))
        rows.append(row)
    return rows


def render_markdown(manifest):
    release = manifest["release"]
    blockers = manifest["release_blockers"]
    open_blockers = [item for item in blockers if item.get("status") in {"pending", "in_progress", "failed", "blocked"}]
    counts = Counter(item.get("status") for item in blockers)
    if open_blockers:
        verdict = [
            "## Readiness verdict",
            "",
            f"**Not ready for publication** as of {release.get('generated_utc')}. "
            f"{len(open_blockers)} of {len(blockers)} tracked blockers remain open "
            f"({counts['blocked']} blocked, {counts['in_progress']} in progress, "
            f"{counts['failed']} failed, {counts['pending']} pending).",
            "",
            "Next actions in ownership order:",
            "",
        ]
        for index, item in enumerate(open_blockers, 1):
            verdict.append(
                f"{index}. **{item.get('owner')}** — {item.get('recommended_resolution')} "
                f"(`{item.get('id')}`)."
            )
    elif release.get("status") == "passed":
        verdict = [
            "## Readiness verdict",
            "",
            f"**Ready for publication according to the tracked gates** as of {release.get('generated_utc')}. "
            f"No tracked blockers remain open ({len(blockers)} total).",
            "",
        ]
    else:
        verdict = [
            "## Readiness verdict",
            "",
            f"**Not ready for publication** as of {release.get('generated_utc')}. "
            f"No tracked blockers remain open, but the overall release state is "
            f"`{release.get('status')}`. Reconcile the release state before publication.",
            "",
        ]
    verdict.append("")
    lines = [
        f"# RizzDAW {release['version']} release readiness",
        "",
        "Generated from `docs/handoff/091-readiness.json` by "
        "`docs/handoff/check_release_readiness.py`. Edit the JSON manifest, then regenerate this file.",
        "",
        *verdict,
        "## Release summary",
        "",
        table(["Field", "Value"], [
            row for row in (
                ("Release version", release.get("version")),
                ("Overall state", release.get("status")),
                ("Generated UTC", release.get("generated_utc")),
                ("Baseline", f"{release.get('baseline_version')} · `{release.get('baseline_revision')}`"),
                ("Candidate source revision", release.get("candidate_source_revision")),
                ("Candidate tree", release.get("candidate_tree")),
                ("Candidate stage", release.get("candidate_stage")),
                ("Verified RC3 base revision", release.get("verified_rc3_base_revision")),
                ("RC4 notice input", release.get("rc4_notice_input_revision")),
                ("Usability R2 input", release.get("usability_r2_input_revision")),
                ("Publication hold", release.get("publication_hold")),
                ("Current integration input", release.get("integration_input_revision")),
                ("Current integration input tree", release.get("integration_input_tree")),
                ("Intended frontend", release.get("intended_frontend")),
                ("Supported operating systems", release.get("supported_operating_systems")),
                ("Build toolchain", release.get("build_toolchain")),
            ) if row[1] is not None
        ]),
        "",
        "## Ownership map",
        "",
        table(["Role", "Status", "Responsibilities", "Evidence"], [
            (owner.get("role"), owner.get("status"), owner.get("responsibilities"),
             evidence_text(owner.get("evidence")))
            for owner in manifest["ownership"]
        ]),
        "",
        "## Source inputs and integration decisions",
        "",
        table(["ID", "Input", "Status", "Owner", "Branch/revision", "Include decision", "Evidence"],
              item_rows(manifest["source_inputs"], ("branch_revision", "include_decision"), include_gate=False)),
        "",
        "## Artifacts and checksums",
        "",
        table(["ID", "Artifact", "Status", "Owner", "SHA-256", "Evidence"],
              item_rows(manifest["artifacts"], ("sha256",), include_gate=False)),
        "",
        "## Artifact requirements",
        "",
        table(["ID", "Requirement", "Gate", "Status", "Owner", "Evidence"],
              item_rows(manifest["artifact_requirements"])),
        "",
        "## Verification matrix",
        "",
        table(["ID", "Requirement", "Gate", "Status", "Owner", "Evidence"],
              item_rows(manifest["verification_requirements"])),
        "",
        "## Dependencies and licensing",
        "",
        table(["ID", "Requirement", "Gate", "Status", "Owner", "Evidence"],
              item_rows(manifest["dependencies"])),
        "",
        "## Known defects",
        "",
        table(["ID", "Defect", "Gate", "Status", "Owner", "Impact", "Evidence"],
              item_rows(manifest["known_defects"], ("impact",))),
        "",
        "## Deferred features",
        "",
        table(["ID", "Feature", "Gate", "Status", "Owner", "Reason", "Evidence"],
              item_rows(manifest["deferred_features"], ("reason",))),
        "",
        "## Release blockers and action map",
        "",
        table(["ID", "Blocker", "Gate", "Status", "Owner", "Impact", "Recommended resolution", "Required verification", "Evidence"],
              item_rows(manifest["release_blockers"], ("impact", "recommended_resolution", "required_verification"))),
        "",
        "## Forge VST3 distribution preparation",
        "",
        table(["Field", "Value"], [
            ("Status", manifest["forge_vst3_distribution"].get("status")),
            ("RizzDAW 0.9.1 dependency", manifest["forge_vst3_distribution"].get("release_dependency")),
        ]),
        "",
        table(["ID", "Requirement", "Gate", "Status", "Owner", "Evidence"],
              item_rows(manifest["forge_vst3_distribution"]["requirements"])),
        "",
    ]
    return "\n".join(lines)


def load(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise ValueError(f"cannot load {path}: {exc}") from exc


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--write-markdown", type=Path)
    parser.add_argument("--check-markdown", type=Path)
    parser.add_argument("--check-evidence-paths", action="store_true",
                        help="verify repository evidence paths exist inside --repo-root")
    parser.add_argument("--repo-root", type=Path, default=Path.cwd(),
                        help="repository root for --check-evidence-paths")
    args = parser.parse_args()
    try:
        manifest = load(args.manifest)
    except ValueError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    errors = validate_manifest(manifest)
    if args.check_evidence_paths:
        errors.extend(validate_evidence_paths(manifest, args.repo_root))
    if errors:
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        return 1

    rendered = render_markdown(manifest)
    if args.write_markdown:
        args.write_markdown.write_text(rendered, encoding="utf-8")
    if args.check_markdown:
        try:
            actual = args.check_markdown.read_text(encoding="utf-8")
        except OSError as exc:
            print(f"FAIL: cannot read Markdown summary: {exc}", file=sys.stderr)
            return 1
        if actual != rendered:
            print(f"FAIL: {args.check_markdown} is not generated from {args.manifest}; regenerate it", file=sys.stderr)
            return 1
    print(f"OK: readiness manifest valid ({args.manifest})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
