"""Validate final bundled-asset notices and MPL package/source-review facts."""

import argparse
import json
import re
from pathlib import Path


def require(checks, name, condition, detail):
    checks.append({"name": name, "passed": bool(condition), "detail": detail})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package_root", type=Path)
    parser.add_argument("inventory", type=Path)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()

    checks = []
    notice_path = args.package_root / "THIRD_PARTY_LICENSES.md"
    inventory = json.loads(args.inventory.read_text())
    text = notice_path.read_text(encoding="utf-8") if notice_path.exists() else ""

    require(checks, "root-notices-present", notice_path.exists(), str(notice_path))
    for key, needles in {
        "inter-notice": ["### Inter 4.1 (OFL-1.1)", "Copyright (c) 2016 The Inter Project Authors", "SIL OPEN FONT LICENSE Version 1.1"],
        "jetbrains-notice": ["### JetBrains Mono 2.304 (OFL-1.1)", "Copyright 2020 The JetBrains Mono Project Authors", "SIL OPEN FONT LICENSE Version 1.1"],
        "lucide-notice": ["### Lucide 0.468.0 (ISC)", "ISC License", "Lucide Contributors 2022"],
    }.items():
        missing = [needle for needle in needles if needle not in text]
        require(checks, key, not missing, "present" if not missing else "missing " + ", ".join(missing))

    mpl_rows = [row for row in inventory["packages"] if row.get("license") == "MPL-2.0"]
    require(checks, "mpl-packages-inventory", len(mpl_rows) == 14, f"{len(mpl_rows)} MPL-2.0 runtime packages in exact final inventory")
    unmodified = all(row.get("source_kind") == "registry" and row.get("source", "").startswith("registry+https://github.com/rust-lang/crates.io-index") and row.get("checksum") and row.get("path") is None for row in mpl_rows)
    require(checks, "mpl-unmodified-registry-sources", unmodified, "all MPL rows are crates.io registry packages with checksums and no path override")

    sections = re.split(r"(?m)^### Mozilla Public License 2\.0\s*$", text)[1:]
    listed = set()
    for section in sections:
        body = section.split("\n### ", 1)[0].split("\n## ", 1)[0]
        listed.update(re.findall(r"^-\s+`([^`\s]+)\s+([^`\s]+)`", body, re.M))
    missing_listings = [f"{row['name']} {row['version']}" for row in mpl_rows if (row["name"], row["version"]) not in listed]
    require(checks, "mpl-packages-listed-in-notices", not missing_listings, "all listed" if not missing_listings else "missing " + ", ".join(missing_listings))
    require(checks, "mpl-license-text-present", "Mozilla Public License Version 2.0" in text and "Exhibit B" in text, f"{len(sections)} MPL sections")

    source_statement = bool(re.search(r"(?im)^\s*(source availability|mpl source availability)\s*:", text))
    require(checks, "mpl-explicit-source-availability-statement", source_statement, "present" if source_statement else "absent; must be supplied in release notes/distribution page or a successor notice before publication")

    passed = sum(row["passed"] for row in checks)
    out = {
        "schema_version": 1,
        "tool": "check_final_license_notices.py",
        "package_root": str(args.package_root),
        "inventory": str(args.inventory),
        "checks": checks,
        "passed_count": passed,
        "failed_count": len(checks) - passed,
        "mpl_package_count": len(mpl_rows),
        "mpl_packages": [{key: row.get(key) for key in ("name", "version", "source", "checksum", "repository", "scopes")} for row in mpl_rows],
        "ok": len(checks) - passed == 0,
        "distribution_review": {
            "bundled_assets_complete": all(row["passed"] for row in checks if row["name"] in {"inter-notice", "jetbrains-notice", "lucide-notice"}),
            "mpl_unmodified_registry_sources": unmodified,
            "mpl_source_availability_statement_present": source_statement,
        },
    }
    rendered = json.dumps(out, indent=2) + "\n"
    if args.json:
        args.json.write_text(rendered)
    print(rendered, end="")
    return 0 if out["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
