#!/usr/bin/env python3
"""Build evidence-gated release notes from a structured JSON input.

Every user-facing summary or known limitation must cite at least one evidence
reference. Draft output is allowed while blockers remain open and is clearly
marked not for publication. `--final` refuses to write final notes until every
tracked release blocker in the readiness manifest is passed/closed.

Input shape:
{
  "schema_version": 1,
  "release_version": "0.9.1",
  "candidate_revision": "<40 hex chars>",
  "sections": [{"title": "...", "items": [{"summary": "...", "evidence": [...]}]}],
  "known_limitations": [{"summary": "...", "evidence": [...]}]
}

Evidence entries are either {"type":"repository","path":"docs/...","label":"..."}
or {"type":"reported","url":"https://...","label":"..."}. Labels are optional.
"""

import argparse
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit

HEX40_RE = re.compile(r"^[0-9a-fA-F]{40}$")
PLACEHOLDER_RE = re.compile(r"\b(?:TBD|TODO|FIXME)\b", re.I)
CLOSED_STATUSES = {"passed", "closed"}


def utcnow():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def load_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise ValueError(f"file not found: {path}")
    except json.JSONDecodeError as exc:
        raise ValueError(f"invalid JSON in {path}: {exc}")


def evidence_items(note):
    for section in note.get("sections", []):
        for item in section.get("items", []):
            yield f"section {section.get('title')!r}", item
    for item in note.get("known_limitations", []):
        yield "known limitation", item


def validate_evidence_entry(entry, repo_root, errors, context):
    if not isinstance(entry, dict):
        errors.append(f"{context}: evidence entry is not an object")
        return
    label = entry.get("label")
    if label is not None and not isinstance(label, str):
        errors.append(f"{context}: evidence label is not a string")
    kind = entry.get("type")
    if kind == "repository":
        raw = entry.get("path")
        if not isinstance(raw, str) or not raw:
            errors.append(f"{context}: repository evidence has no path")
            return
        rel = Path(raw)
        if rel.is_absolute() or ".." in rel.parts:
            errors.append(f"{context}: repository evidence path escapes the repository: {raw}")
            return
        if not (repo_root / rel).is_file():
            errors.append(f"{context}: repository evidence path does not exist: {raw}")
    elif kind == "reported":
        url = entry.get("url")
        parsed = None
        hostname = None
        if isinstance(url, str):
            try:
                parsed = urlsplit(url)
                hostname = parsed.hostname
            except ValueError:
                parsed = None
        if not isinstance(url, str) or parsed is None or parsed.scheme != "https" or not hostname or any(ch.isspace() for ch in url):
            errors.append(f"{context}: reported evidence requires a complete https URL")
    else:
        errors.append(f"{context}: evidence type must be repository or reported")


def validate_item(item, context, repo_root, errors):
    if not isinstance(item, dict):
        errors.append(f"{context}: item is not an object")
        return 0
    summary = item.get("summary")
    if not isinstance(summary, str) or not summary.strip():
        errors.append(f"{context}: summary is empty")
    elif PLACEHOLDER_RE.search(summary):
        errors.append(f"{context}: summary contains an unresolved placeholder")
    evidence = item.get("evidence")
    if not isinstance(evidence, list) or not evidence:
        errors.append(f"{context}: at least one evidence reference is required")
    else:
        for index, entry in enumerate(evidence, 1):
            validate_evidence_entry(entry, repo_root, errors, f"{context} evidence {index}")
    return 1


def validate_input(note, readiness, repo_root):
    errors = []
    if note.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if "title" in note and not isinstance(note.get("title"), str):
        errors.append("title must be a string when present")
    if note.get("release_version") != readiness.get("release", {}).get("version"):
        errors.append("release_version does not match the readiness manifest")
    revision = note.get("candidate_revision")
    if not isinstance(revision, str) or not HEX40_RE.fullmatch(revision):
        errors.append("candidate_revision must be a full 40-character hexadecimal commit")
    else:
        readiness_revision = readiness.get("release", {}).get("candidate_source_revision")
        if not isinstance(readiness_revision, str) or not HEX40_RE.fullmatch(readiness_revision):
            errors.append("readiness manifest candidate_source_revision must be a full 40-character hexadecimal commit")
        elif revision.lower() != readiness_revision.lower():
            errors.append("candidate_revision does not match the readiness manifest candidate source revision")

    sections = note.get("sections")
    if not isinstance(sections, list) or not sections:
        errors.append("sections must be a non-empty list")
        sections = []
    item_count = 0
    for index, section in enumerate(sections, 1):
        if not isinstance(section, dict):
            errors.append(f"section {index}: not an object")
            continue
        if not isinstance(section.get("title"), str) or not section.get("title").strip():
            errors.append(f"section {index}: title is empty")
        items = section.get("items")
        if not isinstance(items, list) or not items:
            errors.append(f"section {index}: items must be a non-empty list")
            continue
        for item_index, item in enumerate(items, 1):
            item_count += validate_item(item, f"section {index} item {item_index}", repo_root, errors)
    limitations = note.get("known_limitations", [])
    if not isinstance(limitations, list):
        errors.append("known_limitations must be a list when present")
        limitations = []
    limitation_count = 0
    for index, item in enumerate(limitations, 1):
        limitation_count += validate_item(item, f"known limitation {index}", repo_root, errors)
    return errors, item_count, limitation_count


def evidence_markdown(entry):
    label = entry.get("label")
    if entry["type"] == "repository":
        target = f"`{entry['path']}`"
    else:
        target = f"[{label or entry['url']}]({entry['url']})"
    if label and entry["type"] == "repository":
        target = f"{label} ({target})"
    return target



def item_markdown_lines(summary, evidence):
    refs = "; ".join(evidence_markdown(entry) for entry in evidence)
    summary_lines = summary.strip().splitlines()
    lines = [f"- {summary_lines[0]}"]
    lines.extend(f"  {line}" for line in summary_lines[1:])
    lines.append(f"  Evidence: {refs}.")
    return lines


def render_markdown(note, final, open_blockers):
    title = note.get("title") or f"RizzDAW {note['release_version']} release notes"
    lines = [f"# {title}", ""]
    if not final:
        lines.extend([
            "**DRAFT — not for publication. Generated from structured input, but release blockers remain open or final mode was not requested.**",
            "",
        ])
    lines.extend([
        f"Release version: `{note['release_version']}`",
        f"Candidate revision: `{note['candidate_revision']}`",
        "",
    ])
    for section in note.get("sections", []):
        lines.extend([f"## {section['title']}", ""])
        for item in section.get("items", []):
            lines.extend(item_markdown_lines(item["summary"], item["evidence"]))
        lines.append("")
    limitations = note.get("known_limitations", [])
    if limitations:
        lines.extend(["## Known limitations", ""])
        for item in limitations:
            lines.extend(item_markdown_lines(item["summary"], item["evidence"]))
        lines.append("")
    if not final:
        lines.extend([
            "## Release gate status",
            "",
            f"This is a draft because {len(open_blockers)} tracked release blocker(s) remain open or `--final` was not requested.",
            "",
        ])
    return "\n".join(lines)


def open_release_blockers(readiness):
    blockers = readiness.get("release_blockers")
    if not isinstance(blockers, list):
        return None
    return [b for b in blockers if not isinstance(b, dict) or b.get("status") not in CLOSED_STATUSES]


def build(args):
    repo_root = args.repo_root.resolve()
    input_path = args.input.resolve()
    readiness_path = args.readiness.resolve()
    note = load_json(input_path)
    readiness = load_json(readiness_path)
    errors, item_count, limitation_count = validate_input(note, readiness, repo_root)
    open_blockers = open_release_blockers(readiness)
    if open_blockers is None:
        errors.append("readiness manifest release_blockers must be a list")
        open_blockers = []
    final = bool(args.final)
    gate_errors = []
    if final and open_blockers:
        gate_errors.append(f"final release notes refused: {len(open_blockers)} tracked release blocker(s) remain open")
    protected = {input_path, readiness_path}
    for _, item in evidence_items(note):
        for entry in item.get("evidence", []) if isinstance(item, dict) else []:
            if isinstance(entry, dict) and entry.get("type") == "repository" and isinstance(entry.get("path"), str):
                rel = Path(entry["path"])
                if not rel.is_absolute() and ".." not in rel.parts:
                    protected.add((repo_root / rel).resolve())
    output_path = args.output_md.resolve()
    json_path = args.json.resolve() if args.json else None
    if output_path in protected:
        errors.append("--output-md must not overwrite the notes input, readiness manifest, or cited evidence")
    if json_path in protected:
        errors.append("--json must not overwrite the notes input, readiness manifest, or cited evidence")
    if json_path and json_path == output_path:
        errors.append("--json and --output-md must be different files")

    report = {
        "schema_version": 1,
        "tool": "build_release_notes",
        "generated_utc": utcnow(),
        "ok": not errors and not gate_errors,
        "final_requested": final,
        "input": str(input_path),
        "readiness": str(readiness_path),
        "release_version": note.get("release_version"),
        "candidate_revision": note.get("candidate_revision"),
        "section_count": len(note.get("sections", [])) if isinstance(note.get("sections"), list) else 0,
        "item_count": item_count,
        "known_limitation_count": limitation_count,
        "open_blocker_count": len(open_blockers),
        "validation_errors": errors,
        "gate_errors": gate_errors,
    }
    json_target_invalid = bool(json_path and (json_path in protected or json_path == output_path))
    if args.json and not json_target_invalid:
        write_json(args.json, report)
    if errors or gate_errors:
        return report, None
    output = render_markdown(note, final, open_blockers)
    args.output_md.parent.mkdir(parents=True, exist_ok=True)
    args.output_md.write_text(output, encoding="utf-8")
    return report, output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="structured release-notes JSON input")
    parser.add_argument("--readiness", type=Path, required=True, help="release readiness manifest")
    parser.add_argument("--output-md", type=Path, required=True)
    parser.add_argument("--json", type=Path, help="write machine-readable validation report")
    parser.add_argument("--repo-root", type=Path, default=Path.cwd())
    parser.add_argument("--final", action="store_true", help="write final notes only when all release blockers are closed")
    args = parser.parse_args()
    try:
        report, output = build(args)
    except (OSError, ValueError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    if report["validation_errors"]:
        for error in report["validation_errors"]:
            print(f"FAIL: {error}", file=sys.stderr)
        return 2
    if report["gate_errors"]:
        for error in report["gate_errors"]:
            print(f"FAIL: {error}", file=sys.stderr)
        return 1
    mode = "final" if args.final else "draft"
    print(f"build_release_notes: {mode} written; {report['item_count']} items, {report['known_limitation_count']} known limitations")
    return 0


if __name__ == "__main__":
    sys.exit(main())
