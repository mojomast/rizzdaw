"""Validate release ZIP structural integrity and exact artifact identity.

Python 3.10+. Checks ZIP readability, CRC integrity, portable/safe entry paths,
and an optional externally supplied sender/expected SHA-256.
"""

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import struct
import sys
import zipfile
import zlib

TOOL = "check_archive_integrity"
SCHEMA_VERSION = 1
HEX64 = re.compile(r"^[0-9a-fA-F]{64}$")
DRIVE = re.compile(r"^[A-Za-z]:")
WINDOWS_FORBIDDEN = set('<>:"|?*')
WINDOWS_RESERVED = {"con", "prn", "aux", "nul", *(f"com{i}" for i in range(1, 10)), *(f"lpt{i}" for i in range(1, 10))}


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed



def raw_central_entries(path):
    """Return raw central/local names before zipfile platform normalization."""
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        expected = len(infos)
        start_dir = archive.start_dir
        local_offsets = [info.header_offset for info in infos]
    entries = []
    with open(path, "rb") as handle:
        handle.seek(start_dir)
        for _ in range(expected):
            header = handle.read(46)
            if len(header) != 46 or header[:4] != b"PK\x01\x02":
                raise ValueError("central directory does not match ZIP entry metadata")
            flags = struct.unpack_from("<H", header, 8)[0]
            name_len, extra_len, comment_len = struct.unpack_from("<HHH", header, 28)
            local_offset = local_offsets[len(entries)]
            raw_name = handle.read(name_len)
            if len(raw_name) != name_len:
                raise ValueError("truncated central-directory file name")
            extra = handle.read(extra_len)
            if len(extra) != extra_len:
                raise ValueError("truncated central-directory extra field")
            handle.seek(comment_len, 1)
            encoding = "utf-8" if flags & 0x800 else "cp437"
            entries.append({
                "raw_name": raw_name,
                "name": raw_name.decode(encoding, errors="replace"),
                "extra": extra,
                "local_offset": local_offset,
            })
        for entry in entries:
            handle.seek(entry["local_offset"])
            local = handle.read(30)
            if len(local) != 30 or local[:4] != b"PK\x03\x04":
                raise ValueError("local header does not match central-directory metadata")
            local_flags = struct.unpack_from("<H", local, 6)[0]
            local_name_len, local_extra_len = struct.unpack_from("<HH", local, 26)
            local_raw_name = handle.read(local_name_len)
            local_extra = handle.read(local_extra_len)
            if len(local_raw_name) != local_name_len or len(local_extra) != local_extra_len:
                raise ValueError("truncated local header name or extra field")
            local_encoding = "utf-8" if local_flags & 0x800 else "cp437"
            entry["local_raw_name"] = local_raw_name
            entry["local_name"] = local_raw_name.decode(local_encoding, errors="replace")
            entry["local_extra"] = local_extra
    return entries


def unicode_path_metadata(raw_name, extra):
    position = 0
    result = {"name": None, "error": None}
    while position + 4 <= len(extra):
        header_id, size = struct.unpack_from("<HH", extra, position)
        position += 4
        if position + size > len(extra):
            result["error"] = "truncated extra field"
            return result
        data = extra[position:position + size]
        position += size
        if header_id != 0x7075:
            continue
        if result["name"] is not None or result["error"] is not None:
            result["error"] = "duplicate Unicode path extra fields"
            return result
        if len(data) < 5 or data[0] != 1:
            result["error"] = "malformed Unicode path extra field"
            continue
        expected_crc = struct.unpack_from("<I", data, 1)[0]
        if expected_crc != (zlib.crc32(raw_name) & 0xffffffff):
            result["error"] = "Unicode path extra-field CRC does not match the corresponding header name"
            continue
        try:
            result["name"] = data[5:].decode("utf-8")
        except UnicodeDecodeError:
            result["error"] = "Unicode path extra field is not valid UTF-8"
    if position != len(extra) and result["error"] is None:
        result["error"] = "trailing malformed extra-field bytes"
    return result

def unsafe_path(name):
    if "\\" in name:
        return "backslash separator"
    if name.startswith("/") or DRIVE.match(name):
        return "absolute path"
    parts = PurePosixPath(name).parts
    if ".." in parts:
        return "parent traversal"
    for part in parts:
        if any(char in WINDOWS_FORBIDDEN or ord(char) < 32 for char in part):
            return "Windows-forbidden character"
        if part.endswith((" ", ".")):
            return "trailing space or dot"
        stem = part.split(".", 1)[0].lower()
        if stem in WINDOWS_RESERVED:
            return "Windows reserved device name"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zip", type=Path, help="release ZIP artifact")
    parser.add_argument("--expected-sha256", help="expected sender/provenance SHA-256")
    parser.add_argument("--json", type=Path, help="write machine-readable result")
    args = parser.parse_args()

    if args.expected_sha256 and not HEX64.fullmatch(args.expected_sha256):
        print("ERROR: --expected-sha256 must be 64 hex characters", file=sys.stderr)
        return 2
    if not args.zip.exists() or not args.zip.is_file():
        print("ERROR: ZIP artifact must be an existing regular file", file=sys.stderr)
        return 2

    checks = []
    ok = True
    actual_hash = sha256_file(args.zip)
    entries = []
    raw_entries = []
    raw_error = None
    testzip_result = None
    crc_error = None
    zip_error = None
    try:
        with zipfile.ZipFile(args.zip) as archive:
            entries = archive.infolist()
            try:
                testzip_result = archive.testzip()
            except (zipfile.BadZipFile, zlib.error) as exc:
                crc_error = str(exc)
    except (OSError, zipfile.BadZipFile, NotImplementedError, RuntimeError) as exc:
        zip_error = str(exc)

    ok &= add(checks, "zip-readable", zip_error is None, "ZIP central directory is readable" if zip_error is None else f"ZIP is not readable: {zip_error}")
    if zip_error is None:
        try:
            raw_entries = raw_central_entries(args.zip)
        except (OSError, ValueError, zipfile.BadZipFile) as exc:
            raw_error = str(exc)
        raw_ok = raw_error is None and len(raw_entries) == len(entries)
        detail = "raw central-directory names are parseable before platform normalization" if raw_ok else f"raw central-directory parse failed: {raw_error or 'entry count mismatch'}"
        ok &= add(checks, "raw-central-directory", raw_ok, detail)
        nonempty = bool(entries)
        ok &= add(checks, "central-directory-nonempty", nonempty, f"{len(entries)} central-directory entries" if nonempty else "ZIP has no entries")
        unicode_errors = []
        header_name_mismatches = []
        extraction_names = []
        unsafe = []
        for entry in raw_entries:
            central_unicode = unicode_path_metadata(entry["raw_name"], entry["extra"])
            local_unicode = unicode_path_metadata(entry["local_raw_name"], entry["local_extra"])
            entry["unicode_name"] = central_unicode["name"]
            entry["local_unicode_name"] = local_unicode["name"]
            for label, meta in (("central", central_unicode), ("local", local_unicode)):
                if meta["error"]:
                    unicode_errors.append(f"{entry['name']} [{label}] ({meta['error']})")
            if entry["raw_name"] != entry["local_raw_name"]:
                header_name_mismatches.append(entry["name"])
            if (central_unicode["name"] is not None and local_unicode["name"] is not None
                    and central_unicode["name"] != local_unicode["name"]):
                unicode_errors.append(f"{entry['name']} (central/local Unicode path mismatch)")
            for label, candidate in (("central", entry["name"]), ("local", entry["local_name"]),
                                     ("central Unicode path extra", central_unicode["name"]),
                                     ("local Unicode path extra", local_unicode["name"])):
                if candidate is None:
                    continue
                reason = unsafe_path(candidate)
                if reason:
                    suffix = "" if label in {"central", "local"} else f" [{label}]"
                    unsafe.append(f"{candidate}{suffix} ({reason})")
            extraction_names.append(central_unicode["name"] or local_unicode["name"] or entry["name"])
        names_ok = not header_name_mismatches
        ok &= add(checks, "local-central-name-consistency", names_ok, "local and central raw member names match" if names_ok else "local/central member-name mismatches: " + "; ".join(header_name_mismatches[:20]))
        unicode_ok = not unicode_errors
        ok &= add(checks, "unicode-path-metadata", unicode_ok, "Unicode path metadata is absent or valid UTF-8 with matching name CRCs" if unicode_ok else "invalid Unicode path metadata: " + "; ".join(unicode_errors[:20]))
        ok &= add(checks, "portable-safe-entry-paths", not unsafe, "all raw and Unicode-extra entry paths are portable relative paths" if not unsafe else "unsafe/non-portable raw entries: " + "; ".join(unsafe[:20]))
        name_counts = Counter(entry["name"] for entry in raw_entries)
        duplicates = sorted(name for name, count in name_counts.items() if count > 1)
        ok &= add(checks, "no-duplicate-exact-names", not duplicates, "no duplicate exact central-directory names" if not duplicates else "duplicate exact names: " + "; ".join(duplicates[:20]))
        extraction_counts = Counter(extraction_names)
        extraction_duplicates = sorted(name for name, count in extraction_counts.items() if count > 1)
        extraction_ok = not extraction_duplicates
        ok &= add(checks, "no-duplicate-extraction-names", extraction_ok, "no duplicate effective extraction paths after Unicode path metadata" if extraction_ok else "duplicate effective extraction paths: " + "; ".join(extraction_duplicates[:20]))
        crc_ok = testzip_result is None and crc_error is None
        detail = "all compressed members pass CRC/decompression validation" if crc_ok else (f"member decompression error: {crc_error}" if crc_error else f"first corrupt member: {testzip_result}")
        ok &= add(checks, "payload-crc", crc_ok, detail)
    if args.expected_sha256:
        expected = args.expected_sha256.lower()
        match = actual_hash == expected
        ok &= add(checks, "expected-sha256", match, "ZIP SHA-256 matches expected provenance hash" if match else f"ZIP SHA-256 mismatch: actual {actual_hash}, expected {expected}")

    report = {
        "schema_version": SCHEMA_VERSION,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "zip": str(args.zip),
        "zip_bytes": args.zip.stat().st_size,
        "zip_sha256": actual_hash,
        "expected_sha256": args.expected_sha256.lower() if args.expected_sha256 else None,
        "entry_count": len(entries),
        "checks": checks,
        "passed_count": sum(1 for item in checks if item["status"] == "passed"),
        "failed_count": sum(1 for item in checks if item["status"] == "failed"),
        "ok": ok,
    }
    if args.json:
        if args.json.exists() and args.json.resolve() == args.zip.resolve():
            print("ERROR: --json must not overwrite the ZIP", file=sys.stderr)
            return 2
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for item in checks:
        print(("PASS" if item["status"] == "passed" else "FAIL") + f" {item['code']}: {item['detail']}")
    print(f"{'ok' if ok else 'failed'}: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
