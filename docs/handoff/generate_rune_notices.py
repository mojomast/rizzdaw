"""Generate reproducible Rune Studio third-party notices with cargo-about.

This Release Engineering helper drives the proposed independent-workspace
about config without editing experimental/rune, appends a deterministic pinned
git-source appendix, and validates the owner-approved BSL-1.0 coverage. It is
not a package-script integration; that integration remains with Windows.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

import check_rune_notices


CARGO_ABOUT_VERSION = "0.9.3"
TARGET = "x86_64-pc-windows-msvc"
REQUIRED_BSL = check_rune_notices.REQUIRED_CRATES


def run(cmd, cwd=None, capture=True):
    result = subprocess.run(cmd, cwd=cwd, text=True,
                            stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.PIPE, check=False)
    if result.returncode:
        detail = (result.stderr or result.stdout or "").strip()
        raise RuntimeError(f"command failed ({result.returncode}): {' '.join(map(str, cmd))}\n{detail}")
    return result.stdout or ""


def same_file(left, right):
    try:
        return left.samefile(right)
    except OSError:
        return left.resolve() == right.resolve()


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(path.read_bytes())


def cargo_about_version():
    text = run(["cargo", "about", "--version"]).strip()
    parts = text.split()
    version = parts[-1] if parts else ""
    if version != CARGO_ABOUT_VERSION:
        raise RuntimeError(f"cargo-about {CARGO_ABOUT_VERSION} required; found {text!r}")
    return version


def verify_repo(repo, revision):
    head = run(["git", "rev-parse", "HEAD"], cwd=repo).strip()
    if revision and head != revision:
        raise RuntimeError(f"source revision mismatch: HEAD is {head}, expected {revision}")
    dirty = run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=repo).strip()
    if dirty:
        raise RuntimeError("tracked working tree is not clean; generate from an exact clean checkout")
    return head


def load_inventory(path, lock_path):
    inventory = json.loads(path.read_text(encoding="utf-8"))
    if inventory.get("tool") != "inventory_dependencies":
        raise RuntimeError(f"not an inventory_dependencies report: {path}")
    actual_lock = sha256_file(lock_path)
    if inventory.get("cargo_lock_sha256") != actual_lock:
        raise RuntimeError(
            f"inventory Cargo.lock SHA-256 {inventory.get('cargo_lock_sha256')} does not match checkout {actual_lock}")
    packages = inventory.get("packages")
    if not isinstance(packages, list) or not packages:
        raise RuntimeError("inventory contains no package rows")
    return inventory


def git_source_appendix(inventory, revision):
    rows = sorted(
        (pkg["name"], pkg["version"], pkg["source"])
        for pkg in inventory["packages"]
        if pkg.get("source_kind") == "git"
    )
    lines = [
        "",
        "## Dependency source appendix",
        "",
        "This appendix is deterministic release evidence generated from the exact",
        "target-filtered dependency inventory. It is not a cargo-about license section.",
        "",
        f"- Source revision: `{revision}`",
        f"- Rune Cargo.lock SHA-256: `{inventory['cargo_lock_sha256']}`",
        f"- cargo-about: `{CARGO_ABOUT_VERSION}`",
        f"- Release target: `{TARGET}`",
        "",
        "### Pinned git sources",
        "",
    ]
    if rows:
        lines += ["| Package | Version | Locked source |", "| --- | --- | --- |"]
        for name, version, source in rows:
            lines.append(f"| `{name}` | `{version}` | `{source}` |")
    else:
        lines.append("No git-sourced packages are present in the inventory.")
    lines.append("")
    return "\n".join(lines), rows


def exact_entry(crate, version):
    return re.compile(
        rf"^\s*[-*]?\s*`?{re.escape(crate)}`?\s+{re.escape(version)}`?\s*$",
        re.I | re.M)


def validate_notice_text(text, inventory, about_crates):
    failures = []
    normalized = check_rune_notices.normalize(text)
    canonical = check_rune_notices.normalize(check_rune_notices.BSL_TEXT)
    if canonical not in normalized:
        failures.append("canonical BSL-1.0 text is absent or truncated")

    bsl_sections = []
    rune_mit_sections = []
    for heading, body, has_child in check_rune_notices.sections(text):
        haystack = f"{heading}\n{body}"
        heading_is_bsl = ("boost software license" in heading.lower()
                          or "bsl-1.0" in heading.lower())
        if heading_is_bsl or (not has_child and "Boost Software License - Version 1.0" in body):
            bsl_sections.append(haystack)
        heading_is_mit = re.search(r"\bmit\b", heading, re.I) is not None
        if heading_is_mit and not has_child and check_rune_notices.RUNE_MIT_COPYRIGHT in body:
            rune_mit_sections.append(haystack)

    for crate, version in REQUIRED_BSL.items():
        entry = exact_entry(crate, version)
        if not any(entry.search(body) for body in bsl_sections):
            failures.append(f"exact BSL crate entry missing from a Boost/BSL section: {crate} {version}")
    if not rune_mit_sections:
        failures.append(f"Rune MIT copyright attribution missing: {check_rune_notices.RUNE_MIT_COPYRIGHT}")
    for crate, version in check_rune_notices.RUNE_MIT_CRATES.items():
        entry = exact_entry(crate, version)
        if not any(entry.search(body) for body in rune_mit_sections):
            failures.append(f"exact Rune MIT crate entry missing from an Anomaly-copyright section: {crate} {version}")

    inventory_rows = {(pkg["name"], pkg["version"]) for pkg in inventory["packages"]}
    about_rows = {(crate["package"]["name"], crate["package"]["version"]) for crate in about_crates}
    unknown = sorted(about_rows - inventory_rows)
    if unknown:
        failures.append("cargo-about rows absent from exact inventory: "
                        + ", ".join(f"{name} {version}" for name, version in unknown[:8]))
    git_rows = sorted((pkg["name"], pkg["version"], pkg["source"])
                      for pkg in inventory["packages"] if pkg.get("source_kind") == "git")
    for name, version, source in git_rows:
        row = f"| `{name}` | `{version}` | `{source}` |"
        if row not in text:
            failures.append(f"pinned git-source appendix row missing: {name} {version}")
    return failures


def generate(args):
    repo = args.repo.resolve()
    manifest = repo / "experimental/rune/Cargo.toml"
    lock_path = repo / "experimental/rune/Cargo.lock"
    if not manifest.is_file() or not lock_path.is_file():
        raise RuntimeError(f"independent Rune workspace not found under {repo}")
    revision = verify_repo(repo, args.source_revision)
    inventory_path = args.inventory.resolve()
    inventory = load_inventory(inventory_path, lock_path)
    cargo_about_version()

    script_dir = Path(__file__).resolve().parent
    config = (args.config or script_dir / "rune-about.toml").resolve()
    template = (args.template or script_dir / "rune-notices.hbs").resolve()
    if not config.is_file() or not template.is_file():
        raise RuntimeError("about config or template is missing")
    protected_inputs = [inventory_path, config, template, manifest, lock_path]
    for output in [args.output] + ([args.json] if args.json else []):
        if any(same_file(output, protected) for protected in protected_inputs):
            raise RuntimeError(f"output must not overwrite an input file: {output}")
    if args.json and same_file(args.output, args.json):
        raise RuntimeError("--json output must differ from the notice output")

    with tempfile.TemporaryDirectory(prefix="rune-notices-") as temp:
        temp = Path(temp)
        about_md = temp / "cargo-about.md"
        about_json = temp / "cargo-about.json"
        base_cmd = [
            "cargo", "about", "generate", "--locked", "--fail", "--workspace",
            "--target", TARGET,
            "-m", str(manifest),
            "-c", str(config),
        ]
        run(base_cmd + ["-o", str(about_md), str(template)], cwd=repo)
        run(base_cmd + ["-o", str(about_json), "--format", "json"], cwd=repo)
        about_data = json.loads(about_json.read_text(encoding="utf-8"))
        text = about_md.read_text(encoding="utf-8")
        appendix, git_rows = git_source_appendix(inventory, revision)
        final_text = text.rstrip() + "\n" + appendix
        failures = validate_notice_text(final_text, inventory, about_data.get("crates", []))
        final_bytes = final_text.encode("utf-8")
        final_sha = sha256_bytes(final_bytes)

        report = {
            "schema_version": 1,
            "tool": "generate_rune_notices",
            "ok": not failures,
            "mode": "check" if args.check else "generate",
            "source_revision": revision,
            "target": TARGET,
            "cargo_about_version": CARGO_ABOUT_VERSION,
            "rune_cargo_lock_sha256": inventory["cargo_lock_sha256"],
            "inventory_package_count": len(inventory["packages"]),
            "cargo_about_package_count": len(about_data.get("crates", [])),
            "pinned_git_package_count": len(git_rows),
            "notice_sha256": final_sha,
            "notice_bytes": len(final_bytes),
            "failures": failures,
        }

        if args.check:
            if not args.output.is_file():
                failures.append(f"check output does not exist: {args.output}")
            else:
                existing = args.output.read_bytes()
                report["existing_sha256"] = sha256_bytes(existing)
                report["reproduced_sha256"] = final_sha
                if existing != final_bytes:
                    failures.append(
                        f"reproducibility mismatch: existing sha256 {report['existing_sha256']} != regenerated {final_sha}")
            report["ok"] = not failures
            report["failures"] = failures
        elif not failures:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_bytes(final_bytes)

        if args.json:
            args.json.parent.mkdir(parents=True, exist_ok=True)
            args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        if failures:
            for failure in failures:
                print(f"FAIL: {failure}", file=sys.stderr)
            return 1
        action = "reproduced" if args.check else "generated"
        print(f"generate_rune_notices: {action} {final_sha} ({len(final_bytes)} bytes, "
              f"{len(git_rows)} pinned git packages)")
        return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd(),
                        help="clean checkout containing experimental/rune")
    parser.add_argument("--inventory", type=Path, required=True,
                        help="exact inventory_dependencies JSON for the same Rune lock")
    parser.add_argument("--output", type=Path, required=True,
                        help="notice Markdown output, or existing output with --check")
    parser.add_argument("--json", type=Path, help="write machine-readable generation evidence")
    parser.add_argument("--source-revision",
                        help="required HEAD commit of --repo, normally the exact release candidate")
    parser.add_argument("--config", type=Path, help="about.toml proposal override")
    parser.add_argument("--template", type=Path, help="notice template override")
    parser.add_argument("--check", action="store_true",
                        help="regenerate and byte-compare --output without overwriting it")
    args = parser.parse_args()
    try:
        return generate(args)
    except (OSError, json.JSONDecodeError, RuntimeError, KeyError, TypeError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
