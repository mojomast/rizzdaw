#!/usr/bin/env python3
"""Review pinned git-source packages in a dependency inventory.

Writes machine-readable and Markdown evidence tying each git dependency to an
exact clean upstream checkout, package manifest path, license files, optional
vendor patch file, file count, byte count, and content digest. This is review
evidence, not owner/integrator approval.
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

GIT_SOURCE_RE = re.compile(
    r"^git\+(?P<url>.*?)(?:\?rev=(?P<rev>[0-9a-fA-F]{40}))?#(?P<sha>[0-9a-fA-F]{40})$"
)
PACKAGE_RE = re.compile(r"(?ms)^\[package\]\s*(.*?)(?=^\[|\Z)")
NAME_RE = re.compile(r"(?m)^name\s*=\s*[\"']([^\"']+)")
VERSION_RE = re.compile(r"(?m)^version\s*=\s*[\"']([^\"']+)")
LICENSE_NAME_RE = re.compile(r"license|copying|notice", re.I)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def utcnow():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def git_output(args, cwd):
    result = subprocess.run(["git", *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip() or f"exit {result.returncode}"
        raise ValueError(f"git {' '.join(args)} failed in {cwd}: {detail}")
    return result.stdout.strip()


def parse_git_source(source):
    match = GIT_SOURCE_RE.fullmatch(source or "")
    if not match:
        return None
    rev = match.group("rev")
    sha = match.group("sha")
    if rev and rev.lower() != sha.lower():
        return None
    return {"url": match.group("url"), "revision": sha.lower()}


def scan_manifests(checkout):
    found = {}
    for root, dirs, files in os.walk(checkout):
        dirs[:] = [d for d in dirs if d not in {".git", "target", "__pycache__"}]
        if "Cargo.toml" not in files:
            continue
        path = Path(root) / "Cargo.toml"
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        package = PACKAGE_RE.search(text)
        if not package:
            continue
        section = package.group(1)
        name = NAME_RE.search(section)
        version = VERSION_RE.search(section)
        if not name or not version:
            continue
        key = (name.group(1), version.group(1))
        found.setdefault(key, []).append(path)
    return found


def content_digest(root):
    entries = []
    total_bytes = 0
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        rel = path.relative_to(root).as_posix()
        if rel.startswith("target/") or "/target/" in rel:
            continue
        digest = sha256_file(path)
        size = path.stat().st_size
        total_bytes += size
        entries.append((rel, size, digest))
    h = hashlib.sha256()
    for rel, size, digest in entries:
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(str(size).encode("ascii"))
        h.update(b"\0")
        h.update(digest.encode("ascii"))
        h.update(b"\0")
    return h.hexdigest(), len(entries), total_bytes


def license_files(checkout, package_dir):
    rows = []
    candidates = []
    for directory in (package_dir, checkout):
        try:
            children = sorted(p for p in directory.iterdir() if p.is_file())
        except OSError:
            continue
        for path in children:
            if LICENSE_NAME_RE.search(path.name):
                candidates.append(path)
    seen = set()
    for path in candidates:
        resolved = path.resolve()
        if resolved in seen:
            continue
        seen.add(resolved)
        rows.append({
            "path": path.relative_to(checkout).as_posix(),
            "sha256": sha256_file(path),
            "bytes": path.stat().st_size,
        })
    return rows


def review(args):
    inventory_path = args.inventory.resolve()
    checkout = args.git_checkout.resolve()
    inventory = json.loads(inventory_path.read_text(encoding="utf-8"))
    packages = [p for p in inventory.get("packages", []) if p.get("source_kind") == "git"]
    if not packages:
        raise ValueError("inventory contains no git-source packages")
    if not checkout.is_dir():
        raise ValueError(f"--git-checkout is not a directory: {checkout}")

    parsed = {}
    errors = []
    for package in packages:
        source = parse_git_source(package.get("source"))
        if source is None:
            errors.append(f"unparseable or internally inconsistent git source: {package.get('name')} {package.get('version')}")
            continue
        key = (source["url"], source["revision"])
        parsed.setdefault(key, []).append(package)
    if errors:
        raise ValueError("; ".join(errors))
    if len(parsed) != 1:
        raise ValueError("this reviewer expects all inventory git packages to share one repository/revision; group multiple pins separately")
    (source_url, revision), source_packages = next(iter(parsed.items()))

    head = git_output(["rev-parse", "HEAD"], checkout).lower()
    if head != revision.lower():
        raise ValueError(f"git checkout HEAD {head} does not match inventory revision {revision}")
    dirty = git_output(["status", "--porcelain", "--untracked-files=no"], checkout)
    if dirty:
        raise ValueError("git checkout has tracked modifications; use a clean exact checkout")

    manifests = scan_manifests(checkout)
    rows = []
    for package in sorted(source_packages, key=lambda p: (p.get("name", ""), p.get("version", ""))):
        name = package.get("name")
        version = package.get("version")
        matches = manifests.get((name, version), [])
        if len(matches) != 1:
            rows.append({
                "name": name,
                "version": version,
                "license": package.get("license"),
                "source": package.get("source"),
                "repository": package.get("repository"),
                "error": f"expected exactly one Cargo.toml match in checkout, found {len(matches)}",
            })
            continue
        manifest = matches[0]
        package_dir = manifest.parent
        rel_dir = package_dir.relative_to(checkout).as_posix()
        digest, file_count, byte_count = content_digest(package_dir)
        licenses = license_files(checkout, package_dir)
        patch = None
        if package_dir.parent.name == "vendor":
            patch_path = package_dir.parent / f"{package_dir.name}.patch"
            if patch_path.is_file():
                patch = {
                    "path": patch_path.relative_to(checkout).as_posix(),
                    "sha256": sha256_file(patch_path),
                    "bytes": patch_path.stat().st_size,
                }
        if rel_dir.startswith("vendor/"):
            release_role = "vendored-upstream-with-rune-patch-or-path-vendoring"
        elif rel_dir.startswith("crates/"):
            release_role = "rune-first-party"
        else:
            release_role = "other-git-source"
        row = {
            "name": name,
            "version": version,
            "license": package.get("license"),
            "source": package.get("source"),
            "repository": package.get("repository"),
            "release_role": release_role,
            "manifest_path": manifest.relative_to(checkout).as_posix(),
            "manifest_sha256": sha256_file(manifest),
            "package_dir": rel_dir,
            "package_file_count": file_count,
            "package_bytes": byte_count,
            "package_content_sha256": digest,
            "license_files": licenses,
            "vendor_patch": patch,
        }
        if not licenses:
            row["error"] = "no license/copying/notice file found in package directory or repository root"
        rows.append(row)

    error_rows = [row for row in rows if row.get("error")]
    report = {
        "schema_version": 1,
        "tool": "review_git_sources",
        "generated_utc": utcnow(),
        "ok": not error_rows,
        "inventory": {
            "path": str(inventory_path),
            "sha256": sha256_file(inventory_path),
            "package_count": inventory.get("package_count"),
            "cargo_lock_sha256": inventory.get("cargo_lock_sha256"),
            "generated_utc": inventory.get("generated_utc"),
        },
        "git_source": {
            "url": source_url,
            "revision": revision,
            "checkout": str(checkout),
            "checkout_head": head,
            "checkout_tracked_clean": True,
        },
        "package_count": len(rows),
        "error_count": len(error_rows),
        "first_party_count": sum(row.get("release_role") == "rune-first-party" for row in rows),
        "vendored_count": sum(row.get("release_role") == "vendored-upstream-with-rune-patch-or-path-vendoring" for row in rows),
        "packages": rows,
        "review_boundary": "technical provenance/license evidence only; owner/integrator approval is still required before closing the release-review blocker",
    }
    return report


def render_markdown(report):
    lines = [
        "# Pinned git-source release review evidence",
        "",
        "Generated by `docs/handoff/review_git_sources.py`. This is technical provenance/license evidence, not owner or integrator approval.",
        "",
        "## Source pin",
        "",
        f"- Repository: `{report['git_source']['url']}`",
        f"- Revision / checkout HEAD: `{report['git_source']['revision']}`",
        f"- Checkout tracked-clean: `{report['git_source']['checkout_tracked_clean']}`",
        f"- Inventory packages reviewed: {report['package_count']} ({report['first_party_count']} Rune first-party, {report['vendored_count']} vendored upstream/path-vendored)",
        f"- Inventory SHA-256: `{report['inventory']['sha256']}`",
        f"- Inventory Cargo.lock SHA-256: `{report['inventory']['cargo_lock_sha256']}`",
        "",
        "## Package evidence",
        "",
        "| Package | Role | Checkout path | License metadata | License files | Patch evidence | Content SHA-256 |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    for row in report["packages"]:
        if row.get("error") and not row.get("manifest_path"):
            lines.append(f"| `{row['name']} {row['version']}` | unresolved | — | `{row.get('license')}` | — | — | ERROR: {row['error']} |")
            continue
        licenses = "<br>".join(f"`{lic['path']}` `{lic['sha256'][:16]}…`" for lic in row["license_files"]) or "none"
        patch = "not present"
        if row.get("vendor_patch"):
            patch = f"`{row['vendor_patch']['path']}` `{row['vendor_patch']['sha256'][:16]}…`"
        error = f"<br>ERROR: {row['error']}" if row.get("error") else ""
        lines.append(
            f"| `{row['name']} {row['version']}` | {row['release_role']} | `{row['package_dir']}` | `{row.get('license')}` | {licenses} | {patch} | `{row['package_content_sha256']}`{error} |"
        )
    lines.extend([
        "",
        "## Required release decision",
        "",
        report["review_boundary"] + ".",
        "",
    ])
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--git-checkout", type=Path, required=True)
    parser.add_argument("--output-json", type=Path, required=True)
    parser.add_argument("--output-md", type=Path)
    args = parser.parse_args()
    try:
        report = review(args)
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    args.output_json.parent.mkdir(parents=True, exist_ok=True)
    args.output_json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    if args.output_md:
        args.output_md.parent.mkdir(parents=True, exist_ok=True)
        args.output_md.write_text(render_markdown(report), encoding="utf-8")
    print(f"review_git_sources: {'ok' if report['ok'] else 'findings'}; {report['package_count']} packages, {report['error_count']} errors")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
