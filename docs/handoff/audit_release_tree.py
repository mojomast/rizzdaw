"""Inventory and audit an extracted RizzDAW release tree or ZIP (Python 3.10+).

The audit complements the release-specific asset checker: it inventories the
payload, records executable hashes, and rejects common developer/build/test
artifacts, credentials, absolute developer paths, links, and source generators
that must not be distributed accidentally.
"""

import argparse
from collections import Counter
from dataclasses import dataclass
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import sys
import zipfile
import zlib


COMMON_REQUIRED = {
    "desktop executable": ("rizzdaw.exe", "rizzdaw"),
    "cli executable": ("rizzdaw-cli.exe", "rizzdaw-cli"),
    "MIT license": ("LICENSE-MIT",),
    "Apache license": ("LICENSE-APACHE",),
    "third-party notices": ("THIRD_PARTY_LICENSES.md",),
    "MCP bridge": ("scripts/rizz-mcp.py",),
    "Glass Ferry example": ("examples/glass-ferry.json",),
}

GUIDES_091 = (
    "agent-guide", "agent-modulation", "agent-sound-design", "first-run",
    "flow-automation", "forge", "forge-design", "forge-playback",
    "forge-warp-quality", "inspire-browser", "inspire-mixer", "listen",
    "listen-design", "mcp", "modulation", "modulation-design", "routing",
    "sound-bass", "styles",
)

SCHEMAS_091 = (
    "forge-patch", "listen", "modulators", "style", "rizz-preset-v1",
    "rizz-project-v1",
)

PROFILES = {
    "rizzdaw-0.9.0": {
        "required": {},
    },
    "rizzdaw-0.9.1": {
        "required": {
            **{f"guide {name}": (f"docs/{name}.md",) for name in GUIDES_091},
            **{f"schema {name}": (f"docs/schema/{name}.schema.json",) for name in SCHEMAS_091},
            "Prism Relay recipe": ("examples/forge/prism-relay.recipe.json",),
            "minimal style pack": ("examples/styles/minimal/style.json",),
            "dubstep style pack": ("examples/styles/dubstep/style.json",),
            "dubstep style guide": ("examples/styles/dubstep/README.md",),
            "Rune Studio executable": ("studio.exe", "studio"),
            "SHA-256 checksums": ("SHA256SUMS.txt",),
            "package provenance README": ("READ-ME-FIRST.md",),
        },
    },
}

FORBIDDEN_PREFIXES = (
    ".git/", "target/", "docs/evidence/", "docs/changes/", "docs/next-level/",
    "tests/", "crates/", "apps/", "benches/", "vendor/",
)
FORBIDDEN_SUFFIXES = (
    ".pdb", ".exp", ".lib", ".obj", ".log", ".tmp", ".bak", ".dmp",
    ".pyc", ".pyo", ".swp", ".rizzpeaks", ".ds_store",
)
FORBIDDEN_NAMES = {
    ".env", "id_rsa", "id_ed25519", "credentials", "credentials.json",
    "token", "token.json", "authkey", "authkey.json",
}
TEXT_SUFFIXES = {
    ".md", ".json", ".py", ".txt", ".xml", ".yaml", ".yml", ".csv",
    ".svg", ".toml", ".hbs",
}
SECRET_RE = re.compile(
    rb"(?:ghp_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,}|"
    rb"xox[baprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|"
    rb"BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY)"
)
DEV_PATH_RE = re.compile(
    rb"(?:[A-Za-z]:(?:\\+|/)Users(?:\\+|/)[^\s\r\n\"']+|/home/[^\s\r\n\"']+|/Users/[^\s\r\n\"']+)"
)
MAX_TEXT_SCAN = 2 * 1024 * 1024
PAYLOAD_READ_ERRORS = (OSError, RuntimeError, zipfile.BadZipFile, zlib.error, EOFError)


@dataclass(frozen=True)
class Entry:
    path: str
    size: int
    executable: bool
    link: bool
    source: object


def posix(path):
    return str(PurePosixPath(path.as_posix()))


def add_finding(findings, severity, code, path, detail):
    findings.append({
        "severity": severity,
        "code": code,
        "path": path,
        "detail": detail,
    })


def load_zip(path):
    entries = []
    with zipfile.ZipFile(path) as archive:
        for info in archive.infolist():
            if info.is_dir():
                continue
            name = PurePosixPath(info.filename)
            if name.is_absolute() or ".." in name.parts:
                entries.append(Entry(str(name), info.file_size, False, False, ("invalid", info.filename)))
                continue
            mode = info.external_attr >> 16
            entries.append(Entry(
                str(name), info.file_size, bool(mode & stat.S_IXUSR),
                stat.S_ISLNK(mode), ("zip", path, info),
            ))
    return entries


def load_directory(path):
    entries = []
    for root, dirs, files in os.walk(path):
        dirs.sort()
        for name in list(dirs):
            full = Path(root) / name
            if full.is_symlink():
                rel = posix(full.relative_to(path))
                entries.append(Entry(rel, 0, False, True, ("file", full)))
                dirs.remove(name)
        for name in sorted(files):
            full = Path(root) / name
            rel = posix(full.relative_to(path))
            try:
                info = full.lstat()
            except OSError:
                continue
            entries.append(Entry(
                rel, info.st_size, bool(info.st_mode & stat.S_IXUSR),
                stat.S_ISLNK(info.st_mode), ("file", full),
            ))
    return entries


def open_entry(entry):
    kind = entry.source[0]
    if kind == "zip":
        archive = zipfile.ZipFile(entry.source[1])
        return archive, archive.open(entry.source[2])
    if kind == "file":
        return None, open(entry.source[1], "rb")
    return None, io.BytesIO(b"")


def sha256_stream(stream, digest=None):
    digest = digest or hashlib.sha256()
    while True:
        block = stream.read(1024 * 1024)
        if not block:
            break
        digest.update(block)
    return digest.hexdigest()


def sha256_file(path):
    with open(path, "rb") as stream:
        return sha256_stream(stream)


def sha256_entry(entry):
    archive, stream = open_entry(entry)
    try:
        return sha256_stream(stream)
    finally:
        stream.close()
        if archive is not None:
            archive.close()


def text_bytes(entry):
    if entry.size > MAX_TEXT_SCAN:
        return None
    archive, stream = open_entry(entry)
    try:
        return stream.read(MAX_TEXT_SCAN + 1)
    finally:
        stream.close()
        if archive is not None:
            archive.close()


def normalize_root(entries):
    if any(entry.source[0] == "invalid" for entry in entries):
        return entries, ""
    files = [entry.path for entry in entries]
    top_files = [path for path in files if "/" not in path]
    top_dirs = {path.split("/", 1)[0] for path in files if "/" in path}
    if not top_files and len(top_dirs) == 1:
        prefix = next(iter(top_dirs)) + "/"
        return [Entry(entry.path[len(prefix):], entry.size, entry.executable, entry.link, entry.source)
                for entry in entries if entry.path.startswith(prefix)], prefix
    return entries, ""


def required_entries(profile):
    required = dict(COMMON_REQUIRED)
    required.update(PROFILES[profile]["required"])
    return required


def audit(path, profile):
    if path.is_dir():
        entries = load_directory(path)
        kind = "directory"
    elif path.is_file() and zipfile.is_zipfile(path):
        entries = load_zip(path)
        kind = "zip"
    else:
        raise ValueError(f"not a release directory or ZIP: {path}")

    entries, root_prefix = normalize_root(entries)
    findings = []
    duplicate_counts = Counter(entry.path for entry in entries)
    for entry_path, count in sorted(duplicate_counts.items()):
        if count > 1:
            add_finding(findings, "error", "duplicate-entry", entry_path,
                        f"archive contains {count} members at the same payload path")
    paths = {entry.path: entry for entry in entries}
    input_sha256 = sha256_file(path) if kind == "zip" else None

    for label, alternatives in sorted(required_entries(profile).items()):
        present = [name for name in alternatives if name in paths]
        if not present:
            add_finding(findings, "error", "missing-required", "/".join(alternatives),
                        f"missing {label}")
        elif paths[present[0]].size == 0:
            add_finding(findings, "error", "empty-required", present[0],
                        f"required {label} is empty")

    for entry in entries:
        lowered = entry.path.lower()
        if entry.source[0] == "invalid":
            add_finding(findings, "error", "unsafe-archive-path", entry.path,
                        "archive member is absolute or escapes the extraction root")
        if entry.link:
            add_finding(findings, "error", "linked-entry", entry.path,
                        "links are not accepted in a portable release payload")
        if entry.size == 0:
            add_finding(findings, "warning", "empty-file", entry.path,
                        "empty payload file")
        if any(lowered.startswith(prefix) for prefix in FORBIDDEN_PREFIXES):
            add_finding(findings, "error", "internal-path", entry.path,
                        "development or internal-only tree included")
        if any(lowered.endswith(suffix) for suffix in FORBIDDEN_SUFFIXES):
            add_finding(findings, "error", "build-or-cache-artifact", entry.path,
                        "build, cache, temporary, or crash artifact included")
        if PurePosixPath(lowered).name in FORBIDDEN_NAMES:
            add_finding(findings, "error", "credential-like-name", entry.path,
                        "credential-like filename included")
        if lowered.endswith(".py") and lowered != "scripts/rizz-mcp.py":
            add_finding(findings, "error", "source-generator-or-test", entry.path,
                        "Python source outside the shipped MCP bridge; generators and test tools stay in the repository")
        if lowered.endswith((".wav", ".mid")) and entry.size < 16:
            add_finding(findings, "error", "truncated-media", entry.path,
                        "media file is too small to be a useful release asset")

        suffix = PurePosixPath(lowered).suffix
        if suffix in TEXT_SUFFIXES and not entry.link:
            try:
                data = text_bytes(entry)
            except PAYLOAD_READ_ERRORS as exc:
                add_finding(findings, "error", "unreadable-file", entry.path,
                            f"payload file could not be read for scanning: {exc}")
                continue
            if data is None or len(data) > MAX_TEXT_SCAN:
                add_finding(findings, "warning", "unscanned-large-text", entry.path,
                            "text-like file exceeds the audit scan limit")
                continue
            secret = SECRET_RE.search(data)
            if secret:
                add_finding(findings, "error", "credential-pattern", entry.path,
                            "credential or token pattern found; rotate if real")
            dev_path = DEV_PATH_RE.search(data)
            if dev_path:
                add_finding(findings, "error", "developer-path", entry.path,
                            f"absolute developer path found: {dev_path.group(0)[:100].decode('utf-8', 'replace')}")

    executables = {}
    for logical, alternatives in (
        ("desktop", ("rizzdaw.exe", "rizzdaw")),
        ("cli", ("rizzdaw-cli.exe", "rizzdaw-cli")),
        ("studio", ("studio.exe", "studio")),
    ):
        for name in alternatives:
            entry = paths.get(name)
            if entry and not entry.link:
                try:
                    executable_hash = sha256_entry(entry)
                except PAYLOAD_READ_ERRORS as exc:
                    executable_hash = None
                    add_finding(findings, "error", "unreadable-executable", entry.path,
                                f"required executable could not be hashed: {exc}")
                executables[logical] = {
                    "path": entry.path,
                    "size": entry.size,
                    "sha256": executable_hash,
                }
                break
    checksum_entry = paths.get("SHA256SUMS.txt")
    if checksum_entry and not checksum_entry.link and checksum_entry.size:
        try:
            checksum_data = text_bytes(checksum_entry)
            checksum_text = checksum_data.decode("utf-8-sig") if checksum_data is not None else None
        except PAYLOAD_READ_ERRORS + (UnicodeError,) as exc:
            checksum_text = None
            add_finding(findings, "error", "unreadable-checksums", checksum_entry.path,
                        f"SHA256SUMS.txt could not be read: {exc}")
        if checksum_text is None and not any(
                item["code"] == "unreadable-checksums" and item["path"] == checksum_entry.path
                for item in findings):
            add_finding(findings, "error", "unreadable-checksums", checksum_entry.path,
                        "SHA256SUMS.txt exceeds the audit scan limit")
        if checksum_text is not None:
            rows = {}
            malformed = 0
            for number, raw in enumerate(checksum_text.splitlines(), 1):
                line = raw.rstrip("\r")
                if not line:
                    continue
                match = re.match(r"^([0-9a-fA-F]{64}) [ *](.+)$", line)
                if not match:
                    malformed += 1
                    add_finding(findings, "error", "malformed-checksum-line",
                                f"SHA256SUMS.txt:{number}", "expected '<sha256>  <path>'")
                    continue
                expected_hash, rel = match.group(1).lower(), match.group(2)
                pure = PurePosixPath(rel)
                if pure.is_absolute() or ".." in pure.parts or not rel or rel.endswith("/"):
                    add_finding(findings, "error", "unsafe-checksum-path",
                                f"SHA256SUMS.txt:{number}", f"unsafe checksum path: {rel}")
                    continue
                if rel in rows:
                    add_finding(findings, "error", "duplicate-checksum-path", rel,
                                "checksum manifest contains duplicate rows for this path")
                rows[rel] = expected_hash
            if not rows and not malformed:
                add_finding(findings, "error", "empty-checksums", checksum_entry.path,
                            "checksum manifest has no rows")

            payload_paths = {entry.path for entry in entries
                             if entry.path != "SHA256SUMS.txt" and entry.source[0] != "invalid"}
            for rel in sorted(set(rows) - payload_paths):
                add_finding(findings, "error", "checksum-unlisted-file", rel,
                            "checksum row has no payload file")
            for rel in sorted(payload_paths - set(rows)):
                add_finding(findings, "error", "checksum-missing-entry", rel,
                            "payload file is missing from SHA256SUMS.txt")
            for rel in sorted(set(rows) & payload_paths):
                entry = paths[rel]
                if entry.link:
                    continue
                try:
                    actual_hash = sha256_entry(entry)
                except PAYLOAD_READ_ERRORS as exc:
                    add_finding(findings, "error", "unreadable-checksum-target", rel,
                                f"checksum target could not be hashed: {exc}")
                    continue
                if actual_hash != rows[rel]:
                    add_finding(findings, "error", "checksum-mismatch", rel,
                                f"SHA256SUMS.txt expected {rows[rel]}, actual {actual_hash}")

    executable_items = sorted(executables.items())
    for index, (left_name, left) in enumerate(executable_items):
        for right_name, right in executable_items[index + 1:]:
            left_hash, right_hash = left["sha256"], right["sha256"]
            if left_hash is not None and left_hash == right_hash:
                add_finding(findings, "error", "identical-executables",
                            f"{left['path']}/{right['path']}",
                            f"{left_name} and {right_name} executable hashes are identical")

    top_level = Counter(path.split("/", 1)[0] for path in paths)
    expected_top = {"rizzdaw", "rizzdaw.exe", "rizzdaw-cli", "rizzdaw-cli.exe", "studio", "studio.exe",
                    "LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_LICENSES.md", "THIRD_PARTY_LICENSES_RUNE.md", "SHA256SUMS.txt", "READ-ME-FIRST.md",
                    "docs", "examples", "scripts"}
    for name in sorted(top_level):
        if name not in expected_top:
            add_finding(findings, "warning", "unexpected-top-level", name,
                        "review whether this top-level payload entry is intended")

    errors = sum(item["severity"] == "error" for item in findings)
    warnings = sum(item["severity"] == "warning" for item in findings)
    return {
        "schema_version": 1,
        "tool": "audit_release_tree",
        "profile": profile,
        "input": {"path": str(path), "kind": kind, "root_prefix": root_prefix,
                  "sha256": input_sha256},
        "artifact_count": len(entries),
        "total_bytes": sum(entry.size for entry in entries),
        "top_level": dict(sorted(top_level.items())),
        "files": [
            {
                "path": entry.path,
                "size": entry.size,
                "executable": entry.executable,
            }
            for entry in sorted(entries, key=lambda item: item.path)
        ],
        "executables": executables,
        "findings": findings,
        "summary": {
            "errors": errors,
            "warnings": warnings,
            "missing_required": sum(item["code"] == "missing-required" for item in findings),
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="extracted release directory or release ZIP")
    parser.add_argument("--profile", choices=sorted(PROFILES), default="rizzdaw-0.9.1")
    parser.add_argument("--json", type=Path, help="write the machine-readable inventory here")
    parser.add_argument("--strict-warnings", action="store_true", help="treat warnings as failures")
    args = parser.parse_args()
    display_path = str(args.path)
    try:
        report = audit(args.path.resolve(strict=True), args.profile)
        report["input"]["path"] = display_path
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2

    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.json:
        args.json.write_text(text, encoding="utf-8")
    else:
        print(text, end="")
    summary = report["summary"]
    print(f"audit_release_tree: {summary['errors']} errors, {summary['warnings']} warnings, "
          f"{report['artifact_count']} files", file=sys.stderr)
    if summary["errors"] or (args.strict_warnings and summary["warnings"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
