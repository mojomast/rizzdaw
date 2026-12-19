"""Inspect PE executable timestamp fields relevant to byte reproducibility."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import struct


def inspect(path):
    data = path.read_bytes()
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_offset:pe_offset + 4] != b"PE\0\0":
        raise ValueError(f"not a PE image: {path}")
    timestamp = struct.unpack_from("<I", data, pe_offset + 8)[0]
    return {
        "name": path.name,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "pe_offset": pe_offset,
        "pe_timestamp": timestamp,
        "pe_timestamp_utc": datetime.fromtimestamp(timestamp, timezone.utc).isoformat().replace("+00:00", "Z") if timestamp else None,
        "filesystem_mtime_utc": datetime.fromtimestamp(path.stat().st_mtime, timezone.utc).isoformat().replace("+00:00", "Z"),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executables", nargs="+", type=Path)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--require-normalized", action="store_true",
                        help="fail unless every PE timestamp is normalized")
    parser.add_argument("--expect-timestamp", type=lambda value: int(value, 0), default=0,
                        help="required normalized PE timestamp value with --require-normalized (default 0)")
    args = parser.parse_args()
    rows = [inspect(path) for path in args.executables]
    failures = []
    if args.require_normalized:
        failures = [row["name"] for row in rows if row["pe_timestamp"] != args.expect_timestamp]
    out = {
        "schema_version": 1,
        "tool": "inspect_pe_reproducibility.py",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "executables": rows,
        "all_timestamps_nonzero": all(row["pe_timestamp"] for row in rows),
        "normalization_required": bool(args.require_normalized),
        "expected_normalized_timestamp": args.expect_timestamp if args.require_normalized else None,
        "unnormalized_executables": failures,
        "normalized": not failures,
        "ok": not failures,
        "interpretation": "Nonzero wall-clock-like PE timestamps mean clean relinks at different times cannot be assumed byte-identical unless linker reproducibility controls normalize them; this inspects executable headers only and does not prove every remaining byte difference.",
    }
    rendered = json.dumps(out, indent=2) + "\n"
    if args.json:
        args.json.write_text(rendered)
    print(rendered, end="")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
