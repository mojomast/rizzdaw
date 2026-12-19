"""Build a content-addressed manifest for a RizzDAW release tree or ZIP.

Python 3.10+. The payload digest covers every payload path, size and content
hash, but intentionally excludes archive timestamps and host-specific metadata
so independently produced archives or extracted trees can be compared.
"""

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import sys
import zipfile

import audit_release_tree


MEDIA_SUFFIXES = {
    ".wav", ".flac", ".mp3", ".ogg", ".aif", ".aiff", ".mid", ".midi",
    ".png", ".jpg", ".jpeg", ".gif", ".webp",
}
SCRIPT_SUFFIXES = {".py", ".ps1", ".sh", ".bat", ".cmd"}
EXECUTABLE_NAMES = {"rizzdaw", "rizzdaw.exe", "rizzdaw-cli", "rizzdaw-cli.exe", "studio", "studio.exe"}


def classify(path, link):
    name = path.rsplit("/", 1)[-1]
    lower = name.lower()
    suffix = Path(lower).suffix
    if link:
        return "link"
    if name in EXECUTABLE_NAMES:
        return "executable"
    if lower.startswith("license") or lower == "third_party_licenses.md":
        return "license"
    if path.endswith(".schema.json"):
        return "schema"
    if path.endswith(".rizz.json"):
        return "project"
    if path.endswith(".recipe.json"):
        return "recipe"
    if suffix in MEDIA_SUFFIXES:
        return "media"
    if suffix in SCRIPT_SUFFIXES:
        return "script"
    if suffix == ".md":
        return "documentation"
    if suffix == ".json":
        return "data"
    return "other"


def link_target(entry):
    kind = entry.source[0]
    if kind == "file":
        return os.readlink(entry.source[1])
    if kind == "zip":
        archive, stream = audit_release_tree.open_entry(entry)
        try:
            return stream.read(entry.size + 1).decode("utf-8", errors="replace")
        finally:
            stream.close()
            if archive is not None:
                archive.close()
    return None


def file_records(entries):
    records = []
    for entry in entries:
        if entry.source[0] == "invalid":
            raise ValueError(f"unsafe archive path cannot be manifested: {entry.path}")
        target = link_target(entry) if entry.link else None
        content_sha256 = None if entry.link else audit_release_tree.sha256_entry(entry)
        records.append({
            "path": entry.path,
            "size": entry.size,
            "sha256": content_sha256,
            "executable": entry.executable,
            "link": entry.link,
            "link_target": target,
            "kind": classify(entry.path, entry.link),
        })
    return sorted(records, key=lambda item: (
        item["path"], item["size"], item["sha256"] or item["link_target"] or ""
    ))


def payload_digest(records):
    digest = hashlib.sha256()
    for record in records:
        content = record["sha256"] or "link:" + (record["link_target"] or "")
        digest.update(record["path"].encode("utf-8"))
        digest.update(b"\0")
        digest.update(str(record["size"]).encode("ascii"))
        digest.update(b"\0")
        digest.update(content.encode("utf-8"))
        digest.update(b"\n")
    return digest.hexdigest()


def build_manifest(path, profile, release_version, source_revision=None):
    if path.is_dir():
        entries = audit_release_tree.load_directory(path)
        kind = "directory"
        input_sha256 = None
    elif path.is_file() and zipfile.is_zipfile(path):
        entries = audit_release_tree.load_zip(path)
        kind = "zip"
        input_sha256 = audit_release_tree.sha256_file(path)
    else:
        raise ValueError(f"not a release directory or ZIP: {path}")
    entries, root_prefix = audit_release_tree.normalize_root(entries)
    records = file_records(entries)
    counts = Counter(record["kind"] for record in records)
    return {
        "schema_version": 1,
        "tool": "build_release_manifest",
        "generated_utc": datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z"),
        "release_version": release_version,
        "source_revision": source_revision,
        "profile": profile,
        "input": {
            "path": str(path),
            "kind": kind,
            "root_prefix": root_prefix,
            "sha256": input_sha256,
        },
        "artifact_count": len(records),
        "total_bytes": sum(record["size"] for record in records),
        "kind_counts": dict(sorted(counts.items())),
        "payload_sha256": payload_digest(records),
        "payload_digest_rule": "SHA-256 over sorted payload path, size and content SHA-256/link target; archive timestamps and executable bits excluded",
        "files": records,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="extracted release directory or release ZIP")
    parser.add_argument("--profile", choices=sorted(audit_release_tree.PROFILES), default="rizzdaw-0.9.1")
    parser.add_argument("--release-version", required=True, help="release version recorded in the manifest")
    parser.add_argument("--source-revision", help="exact integrated source revision, when selected")
    parser.add_argument("--json", type=Path, help="write the machine-readable manifest here")
    args = parser.parse_args()
    display_path = str(args.path)
    try:
        input_path = args.path.resolve(strict=True)
        if args.json is not None and input_path.is_dir():
            output_path = args.json.resolve()
            try:
                output_path.relative_to(input_path)
            except ValueError:
                pass
            else:
                raise ValueError("manifest output must be outside the measured release tree")
        manifest = build_manifest(
            input_path, args.profile,
            args.release_version, args.source_revision,
        )
        manifest["input"]["path"] = display_path
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    payload = json.dumps(manifest, indent=2, sort_keys=True) + "\n"
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(payload, encoding="utf-8")
    else:
        print(payload, end="")
    print(f"build_release_manifest: {manifest['artifact_count']} files, "
          f"payload sha256 {manifest['payload_sha256']}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
