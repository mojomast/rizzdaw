"""Run repeatable RizzDAW release-candidate artifact verification (Python 3.10+).

The orchestrator runs the release-engineering checkers against a trusted
extracted package and optionally against the exact archive it came from. It
writes one machine-readable summary plus per-step command/stdout/stderr logs.
Python 3.10+ is enough for static checks and upgrade/rollback; smoke and
cross-version compatibility execute packaged binaries, are opt-in, and require
Python 3.12+.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


SCRIPT_DIR = Path(__file__).resolve().parent
DEFAULT_STEPS = {
    "archive-integrity", "audit-archive", "audit-tree", "manifest-archive", "manifest-tree",
    "manifest-compare", "assets", "rune-notices", "package-readme", "inventories", "version",
    "composition-manifest", "composition-source",
}
OPTIONAL_STEPS = {"smoke-cli", "compat", "upgrade-rollback", "package-hardening"}
ALL_STEPS = DEFAULT_STEPS | OPTIONAL_STEPS
REVISION_RE = re.compile(r"^[0-9a-fA-F]{40}$")


def utcnow():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def inside(child, parent):
    try:
        child.relative_to(parent)
        return True
    except ValueError:
        return False


def output_ref(path, output_dir):
    try:
        return path.relative_to(output_dir).as_posix()
    except ValueError:
        return str(path)


def write_json(path, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def run_step(name, command, output_dir, timeout):
    step_dir = output_dir / "steps" / name
    step_dir.mkdir(parents=True, exist_ok=False)
    rendered = [str(part) for part in command]
    write_json(step_dir / "command.json", {
        "argv": rendered,
        "cwd": str(Path.cwd()),
    })
    try:
        result = subprocess.run(rendered, capture_output=True, timeout=timeout)
        exit_code = result.returncode
        stdout = result.stdout
        stderr = result.stderr
        error = None
    except (OSError, subprocess.TimeoutExpired) as exc:
        exit_code = None
        stdout = getattr(exc, "stdout", None) or b""
        stderr = getattr(exc, "stderr", None) or b""
        error = str(exc)
    (step_dir / "stdout.log").write_bytes(stdout)
    (step_dir / "stderr.log").write_bytes(stderr)
    if error is not None:
        (step_dir / "error.txt").write_text(error + "\n", encoding="utf-8")
    status = "passed" if exit_code == 0 else "failed"
    return {
        "name": name,
        "status": status,
        "exit_code": exit_code,
        "command": rendered,
        "stdout_log": output_ref(step_dir / "stdout.log", output_dir),
        "stderr_log": output_ref(step_dir / "stderr.log", output_dir),
        "error": error,
    }


def skipped(name, reason):
    return {
        "name": name,
        "status": "skipped",
        "exit_code": None,
        "command": [],
        "stdout_log": None,
        "stderr_log": None,
        "error": reason,
    }


def git_output(args, cwd):
    result = subprocess.run(["git", *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip() or f"exit {result.returncode}"
        raise ValueError(f"git {' '.join(args)} failed in {cwd}: {detail}")
    return result.stdout.strip()


def validate_source_root(path, revision):
    if not (path / "Cargo.toml").is_file():
        raise ValueError(f"--source-root has no Cargo.toml: {path}")
    head = git_output(["rev-parse", "HEAD"], path)
    if head.lower() != revision.lower():
        raise ValueError(f"--source-root HEAD {head} does not match --source-revision {revision}")
    dirty = git_output(["status", "--porcelain", "--untracked-files=no"], path)
    if dirty:
        raise ValueError("--source-root has tracked modifications; use a clean exact checkout")


def candidate_cli(root):
    for name in ("rizzdaw-cli.exe", "rizzdaw-cli"):
        path = root / name
        if path.is_file():
            return path
    return None


def build_steps(args, output_dir):
    py = sys.executable
    steps = []

    def add(name, command):
        steps.append((name, command))

    audit_extra = ["--strict-warnings"] if args.strict_warnings else []
    if args.zip:
        archive_cmd = [py, SCRIPT_DIR / "check_archive_integrity.py", args.zip,
                       "--json", output_dir / "archive-integrity.json"]
        if args.expected_zip_sha256:
            archive_cmd.extend(["--expected-sha256", args.expected_zip_sha256])
        add("archive-integrity", archive_cmd)
        add("audit-archive", [py, SCRIPT_DIR / "audit_release_tree.py", args.zip,
                              "--profile", args.profile, "--json", output_dir / "audit-archive.json"]
                            + audit_extra)
        add("manifest-archive", [py, SCRIPT_DIR / "build_release_manifest.py", args.zip,
                                 "--profile", args.profile, "--release-version", args.release_version,
                                 "--source-revision", args.source_revision,
                                 "--json", output_dir / "manifest-archive.json"])
    add("audit-tree", [py, SCRIPT_DIR / "audit_release_tree.py", args.root,
                       "--profile", args.profile, "--json", output_dir / "audit-tree.json"]
                      + audit_extra)
    add("manifest-tree", [py, SCRIPT_DIR / "build_release_manifest.py", args.root,
                          "--profile", args.profile, "--release-version", args.release_version,
                          "--source-revision", args.source_revision,
                          "--json", output_dir / "manifest-tree.json"])
    if args.zip:
        add("manifest-compare", [py, SCRIPT_DIR / "compare_release_manifests.py",
                                 output_dir / "manifest-archive.json", output_dir / "manifest-tree.json",
                                 "--json", output_dir / "manifest-compare.json"])
    add("assets", [py, SCRIPT_DIR / "check_091_assets.py", args.root])
    add("rune-notices", [py, SCRIPT_DIR / "check_rune_notices.py", args.root,
                         "--json", output_dir / "rune-notices.json"])
    if args.readme_variant and args.source_root:
        source_root = args.source_root.resolve()
        source_tree = git_output(["rev-parse", "HEAD^{tree}"], source_root)
        commit_date = git_output(["show", "-s", "--format=%cI", "HEAD"], source_root)
        add("package-readme", [py, SCRIPT_DIR / "check_package_readme.py", args.root,
                               "--source-revision", args.source_revision,
                               "--source-tree", source_tree,
                               "--commit-date", commit_date,
                               "--variant", args.readme_variant,
                               "--json", output_dir / "package-readme.json"])
    if args.root_inventory and args.rune_inventory and args.git_source_review and args.source_root:
        add("inventories", [py, SCRIPT_DIR / "check_release_inventories.py",
                            "--source-root", args.source_root,
                            "--root-inventory", args.root_inventory,
                            "--rune-inventory", args.rune_inventory,
                            "--git-source-review", args.git_source_review,
                            "--json", output_dir / "inventories.json"])
    if args.composition_manifest:
        composition_cmd = [py, SCRIPT_DIR / "check_composition_manifest.py", args.composition_manifest,
                           "--json", output_dir / "composition-manifest.json",
                           "--expect-candidate-revision", args.source_revision]
        if args.source_root:
            source_tree = git_output(["rev-parse", "HEAD^{tree}"], args.source_root)
            composition_cmd.extend(["--repo-root", args.source_root,
                                    "--expect-candidate-tree", source_tree])
        if args.zip:
            composition_cmd.extend(["--expect-artifact-sha256", sha256_file(args.zip),
                                    "--expect-artifact-bytes", str(args.zip.stat().st_size)])
        if args.expected_usability_input:
            composition_cmd.extend(["--expected-usability-input", args.expected_usability_input])
        if args.expected_template_location_input:
            composition_cmd.extend(["--expected-template-location-input", args.expected_template_location_input,
                                    "--expected-template-location-tree", args.expected_template_location_tree])
        if args.expected_device_memory_input:
            composition_cmd.extend(["--expected-device-memory-input", args.expected_device_memory_input,
                                    "--expected-device-memory-tree", args.expected_device_memory_tree])
        if args.expected_menu_hint_input:
            composition_cmd.extend(["--expected-menu-hint-input", args.expected_menu_hint_input,
                                    "--expected-menu-hint-tree", args.expected_menu_hint_tree])
        if args.expected_overlay_checker_revision:
            composition_cmd.extend(["--expected-overlay-checker-revision", args.expected_overlay_checker_revision])
        if args.expected_welcome_successor_revision:
            composition_cmd.extend(["--expected-welcome-successor-revision", args.expected_welcome_successor_revision,
                                    "--expected-welcome-successor-tree", args.expected_welcome_successor_tree,
                                    "--expected-welcome-successor-blob", args.expected_welcome_successor_blob])
        add("composition-manifest", composition_cmd)
        if args.source_root and args.expected_usability_input:
            source_cmd = [py, SCRIPT_DIR / "check_composition_source.py",
                          "--repo-root", args.source_root,
                          "--candidate-revision", args.source_revision,
                          "--expected-usability-input", args.expected_usability_input,
                          "--json", output_dir / "composition-source.json"]
            if args.expected_template_location_input:
                source_cmd.extend(["--expected-template-location-input", args.expected_template_location_input])
            if args.expected_device_memory_input:
                source_cmd.extend(["--expected-device-memory-input", args.expected_device_memory_input])
            if args.expected_menu_hint_input:
                source_cmd.extend(["--expected-menu-hint-input", args.expected_menu_hint_input])
            add("composition-source", source_cmd)
    if args.require_package_hardening:
        hardening_cmd = [py, SCRIPT_DIR / "check_package_hardening_evidence.py", args.package_hardening_evidence,
                         "--expected-source-revision", args.source_revision,
                         "--package-root", args.root,
                         "--msi", args.msi,
                         "--json", output_dir / "package-hardening.json"]
        if args.source_root:
            source_tree = git_output(["rev-parse", "HEAD^{tree}"], args.source_root)
            hardening_cmd.extend(["--expected-source-tree", source_tree])
        if args.expected_msi_sha256:
            hardening_cmd.extend(["--expected-msi-sha256", args.expected_msi_sha256])
        add("package-hardening", hardening_cmd)
    if args.source_root:
        add("version", [py, SCRIPT_DIR / "check_release_version.py", args.release_version,
                        "--root", args.source_root, "--package-root", args.root,
                        "--package-manifest", Path("experimental/rune/Cargo.toml"),
                        "--json", output_dir / "version.json"])
    if args.run_smoke:
        add("smoke-cli", [py, SCRIPT_DIR / "smoke_091_cli.py", args.root,
                          "--expect-version", args.release_version])
    if args.old_cli:
        cli = candidate_cli(args.root)
        examples = args.examples or args.root / "examples"
        if cli is not None:
            add("compat", [py, SCRIPT_DIR / "check_091_compat.py", args.old_cli,
                           cli, examples, output_dir / "compat-work"])
            if args.upgrade_project:
                add("upgrade-rollback", [py, SCRIPT_DIR / "check_upgrade_rollback.py", args.old_cli,
                                         cli, args.upgrade_project, output_dir / "upgrade-rollback-work",
                                         "--json", output_dir / "upgrade-rollback.json"])
    return steps


def selected_steps(args, available):
    skip = set(args.skip or ())
    unknown_skip = skip - ALL_STEPS
    if unknown_skip:
        raise ValueError("unknown --skip step(s): " + ", ".join(sorted(unknown_skip)))
    return [(name, command) for name, command in available if name not in skip]


def verify(args):
    root = args.root.resolve()
    output_dir = args.output_dir.resolve()
    if not root.is_dir():
        raise ValueError(f"extracted package root is not a directory: {root}")
    if not REVISION_RE.fullmatch(args.source_revision):
        raise ValueError("--source-revision must be a full 40-character hexadecimal commit")
    args.source_revision = args.source_revision.lower()
    if args.expected_usability_input and args.expected_usability_r3 and args.expected_usability_input.lower() != args.expected_usability_r3.lower():
        raise ValueError("--expected-usability-input conflicts with deprecated --expected-usability-r3")
    args.expected_usability_input = (args.expected_usability_input or args.expected_usability_r3 or "").lower() or None
    if args.timeout <= 0:
        raise ValueError("--timeout must be positive")
    if args.expected_zip_sha256 and not re.fullmatch(r"[0-9a-fA-F]{64}", args.expected_zip_sha256):
        raise ValueError("--expected-zip-sha256 must be exactly 64 hexadecimal characters")
    if args.expected_zip_sha256 and not args.zip:
        raise ValueError("--expected-zip-sha256 requires --zip")
    if args.readme_variant is not None and (not args.readme_variant.strip() or args.readme_variant != args.readme_variant.strip() or any(c in args.readme_variant for c in "\r\n`")):
        raise ValueError("--readme-variant must be a single trimmed line without backticks")
    if args.readme_variant and not args.source_root:
        raise ValueError("--readme-variant requires --source-root")
    inventory_inputs = [args.root_inventory, args.rune_inventory, args.git_source_review]
    if any(inventory_inputs) and not all(inventory_inputs):
        raise ValueError("--root-inventory, --rune-inventory and --git-source-review must be supplied together")
    for label, path in (("--root-inventory", args.root_inventory), ("--rune-inventory", args.rune_inventory), ("--git-source-review", args.git_source_review)):
        if path and not path.is_file():
            raise ValueError(f"{label} is not a file: {path}")
    if any(inventory_inputs) and not args.source_root:
        raise ValueError("dependency inventory validation requires --source-root")
    if args.composition_manifest and not args.composition_manifest.is_file():
        raise ValueError(f"--composition-manifest is not a file: {args.composition_manifest}")
    if args.expected_usability_input and not REVISION_RE.fullmatch(args.expected_usability_input):
        raise ValueError("--expected-usability-input must be a full 40-character hexadecimal commit")
    if args.expected_usability_input and not args.composition_manifest:
        raise ValueError("--expected-usability-input requires --composition-manifest")
    if args.expected_template_location_input:
        args.expected_template_location_input = args.expected_template_location_input.lower()
        args.expected_template_location_tree = (args.expected_template_location_tree or "").lower()
        if not REVISION_RE.fullmatch(args.expected_template_location_input):
            raise ValueError("--expected-template-location-input must be a full 40-character hexadecimal commit")
        if not REVISION_RE.fullmatch(args.expected_template_location_tree):
            raise ValueError("--expected-template-location-tree must be a full 40-character hexadecimal tree")
        if not args.composition_manifest:
            raise ValueError("--expected-template-location-input requires --composition-manifest")
    elif args.expected_template_location_tree:
        raise ValueError("--expected-template-location-tree requires --expected-template-location-input")
    for label, input_attr, tree_attr, requires_template in (
            ("device-memory", "expected_device_memory_input", "expected_device_memory_tree", True),
            ("menu-hint", "expected_menu_hint_input", "expected_menu_hint_tree", False)):
        input_value = getattr(args, input_attr)
        tree_value = getattr(args, tree_attr)
        if input_value:
            input_value = input_value.lower()
            tree_value = (tree_value or "").lower()
            setattr(args, input_attr, input_value)
            setattr(args, tree_attr, tree_value)
            if not REVISION_RE.fullmatch(input_value):
                raise ValueError(f"--expected-{label}-input must be a full 40-character hexadecimal commit")
            if not REVISION_RE.fullmatch(tree_value):
                raise ValueError(f"--expected-{label}-tree must be a full 40-character hexadecimal tree")
            if not args.composition_manifest:
                raise ValueError(f"--expected-{label}-input requires --composition-manifest")
            if requires_template and not args.expected_template_location_input:
                raise ValueError(f"--expected-{label}-input requires --expected-template-location-input")
        elif tree_value:
            raise ValueError(f"--expected-{label}-tree requires --expected-{label}-input")
    if args.expected_overlay_checker_revision:
        args.expected_overlay_checker_revision = args.expected_overlay_checker_revision.lower()
        if not REVISION_RE.fullmatch(args.expected_overlay_checker_revision):
            raise ValueError("--expected-overlay-checker-revision must be a full 40-character hexadecimal commit")
        if not args.composition_manifest:
            raise ValueError("--expected-overlay-checker-revision requires --composition-manifest")
    args.expected_welcome_successor_revision = (args.expected_welcome_successor_revision or "").lower() or None
    args.expected_welcome_successor_tree = (args.expected_welcome_successor_tree or "").lower() or None
    args.expected_welcome_successor_blob = (args.expected_welcome_successor_blob or "").lower() or None
    welcome_values = (args.expected_welcome_successor_revision, args.expected_welcome_successor_tree, args.expected_welcome_successor_blob)
    if any(welcome_values) and not all(welcome_values):
        raise ValueError("--expected-welcome-successor-revision, --expected-welcome-successor-tree and --expected-welcome-successor-blob must be supplied together")
    if any(value and not REVISION_RE.fullmatch(value) for value in welcome_values):
        raise ValueError("expected Welcome successor commit/tree/blob values must be full 40-character hexadecimal object IDs")
    if all(welcome_values) and not args.composition_manifest:
        raise ValueError("expected Welcome successor pins require --composition-manifest")
    if args.expected_overlay_checker_revision in {"a2ff112f7c7046b1724127734b4ec2ac06cb5518", "69f2387435b2b0c764256d812196d655132ec087"} and not all(welcome_values):
        raise ValueError("successor-aware overlay a2ff112f/69f23874 requires all three independent --expected-welcome-successor pins")
    if args.expected_msi_sha256:
        args.expected_msi_sha256 = args.expected_msi_sha256.lower()
        if not re.fullmatch(r"[0-9a-f]{64}", args.expected_msi_sha256):
            raise ValueError("--expected-msi-sha256 must be exactly 64 lowercase hexadecimal characters")
    if args.package_hardening_evidence or args.msi or args.expected_msi_sha256 or args.require_package_hardening:
        if not args.require_package_hardening:
            raise ValueError("package-hardening inputs require --require-package-hardening")
        if not args.package_hardening_evidence or not args.package_hardening_evidence.is_file():
            raise ValueError("--require-package-hardening requires an existing --package-hardening-evidence JSON")
        if not args.msi or not args.msi.is_file():
            raise ValueError("--require-package-hardening requires an existing --msi artifact")
        if not args.expected_msi_sha256:
            raise ValueError("--require-package-hardening requires --expected-msi-sha256 for external artifact binding")
        if not args.source_root:
            raise ValueError("--require-package-hardening requires --source-root so the exact runtime source tree can be bound")
    if args.require_complete:
        missing = []
        if not args.zip:
            missing.append("--zip")
        if not args.expected_zip_sha256:
            missing.append("--expected-zip-sha256")
        if not args.source_root:
            missing.append("--source-root")
        if not args.strict_warnings:
            missing.append("--strict-warnings")
        if not args.run_smoke:
            missing.append("--run-smoke")
        if not args.old_cli:
            missing.append("--old-cli")
        if not args.upgrade_project:
            missing.append("--upgrade-project")
        if not args.readme_variant:
            missing.append("--readme-variant")
        if not args.root_inventory:
            missing.append("--root-inventory")
        if not args.rune_inventory:
            missing.append("--rune-inventory")
        if not args.git_source_review:
            missing.append("--git-source-review")
        if not args.composition_manifest:
            missing.append("--composition-manifest")
        if not args.expected_usability_input:
            missing.append("--expected-usability-input")
        if not args.expected_template_location_input:
            missing.append("--expected-template-location-input")
        if not args.expected_template_location_tree:
            missing.append("--expected-template-location-tree")
        if not args.expected_device_memory_input:
            missing.append("--expected-device-memory-input")
        if not args.expected_device_memory_tree:
            missing.append("--expected-device-memory-tree")
        if not args.expected_menu_hint_input:
            missing.append("--expected-menu-hint-input")
        if not args.expected_menu_hint_tree:
            missing.append("--expected-menu-hint-tree")
        if not args.expected_overlay_checker_revision:
            missing.append("--expected-overlay-checker-revision")
        if not args.expected_welcome_successor_revision:
            missing.append("--expected-welcome-successor-revision")
        if not args.expected_welcome_successor_tree:
            missing.append("--expected-welcome-successor-tree")
        if not args.expected_welcome_successor_blob:
            missing.append("--expected-welcome-successor-blob")
        if missing:
            raise ValueError("--require-complete final acceptance requires: " + ", ".join(missing))
    requested_skip = set(args.skip or ())
    smoke_selected = args.run_smoke and "smoke-cli" not in requested_skip
    compat_selected = args.old_cli and "compat" not in requested_skip
    if (smoke_selected or compat_selected) and sys.version_info < (3, 12):
        raise ValueError("--run-smoke and --old-cli compatibility require Python 3.12+; rerun with Python 3.12 or newer")
    if (args.zip and "manifest-compare" not in requested_skip and
            ("manifest-archive" in requested_skip or "manifest-tree" in requested_skip)):
        raise ValueError("manifest comparison requires both manifest-archive and manifest-tree; also pass --skip manifest-compare when either input is skipped")
    if args.source_root:
        validate_source_root(args.source_root.resolve(), args.source_revision)
    if inside(output_dir, root):
        raise ValueError("--output-dir must be outside the extracted package root")
    output_dir.mkdir(parents=True, exist_ok=True)
    if any(output_dir.iterdir()):
        raise ValueError(f"--output-dir must be empty: {output_dir}")
    if args.zip and not args.zip.is_file():
        raise ValueError(f"--zip is not a file: {args.zip}")
    if args.old_cli and not args.old_cli.is_file():
        raise ValueError(f"--old-cli is not a file: {args.old_cli}")
    if args.old_cli and candidate_cli(root) is None:
        raise ValueError("--old-cli was supplied but the package has no rizzdaw-cli executable")
    if args.upgrade_project:
        if not args.upgrade_project.is_file():
            raise ValueError(f"--upgrade-project is not a file: {args.upgrade_project}")
        if not args.old_cli:
            raise ValueError("--upgrade-project requires --old-cli")

    available = build_steps(args, output_dir)
    selected = selected_steps(args, available)
    selected_names = {name for name, _ in selected}
    checks = []
    for name, command in selected:
        checks.append(run_step(name, command, output_dir, args.timeout))
    for name in sorted((DEFAULT_STEPS | OPTIONAL_STEPS) - selected_names):
        reason = "not requested"
        if name == "version" and not args.source_root:
            reason = "requires --source-root"
        elif name == "smoke-cli" and not args.run_smoke:
            reason = "requires --run-smoke because it executes packaged binaries"
        elif name == "compat" and not args.old_cli:
            reason = "requires --old-cli because it executes packaged binaries"
        elif name == "upgrade-rollback" and not args.upgrade_project:
            reason = "requires --upgrade-project and --old-cli because it executes packaged binaries"
        elif name == "archive-integrity" and not args.zip:
            reason = "requires --zip"
        elif name == "package-readme" and not args.readme_variant:
            reason = "requires --readme-variant and --source-root"
        elif name == "inventories" and not (args.root_inventory and args.rune_inventory and args.git_source_review):
            reason = "requires --root-inventory, --rune-inventory, --git-source-review and --source-root"
        elif name == "composition-manifest" and not args.composition_manifest:
            reason = "requires --composition-manifest"
        elif name == "composition-source" and not (args.composition_manifest and args.source_root and args.expected_usability_input):
            reason = "requires --composition-manifest, --source-root and --expected-usability-input"
        elif name == "package-hardening" and not args.require_package_hardening:
            reason = "requires --require-package-hardening, evidence JSON, MSI identity and --source-root"
        elif name in (args.skip or ()):
            reason = "skipped by --skip"
        elif name in {"audit-archive", "manifest-archive", "manifest-compare"} and not args.zip:
            reason = "requires --zip"
        checks.append(skipped(name, reason))

    failed = [check for check in checks if check["status"] == "failed"]
    passed = [check for check in checks if check["status"] == "passed"]
    skipped_count = sum(check["status"] == "skipped" for check in checks)
    incomplete = skipped_count if args.require_complete else 0
    report = {
        "schema_version": 1,
        "tool": "verify_release_candidate",
        "generated_utc": utcnow(),
        "ok": not failed and not incomplete,
        "root": str(root),
        "zip": str(args.zip.resolve()) if args.zip else None,
        "zip_sha256": sha256_file(args.zip) if args.zip else None,
        "profile": args.profile,
        "release_version": args.release_version,
        "source_revision": args.source_revision,
        "smoke_requested": bool(args.run_smoke),
        "compat_requested": bool(args.old_cli),
        "expected_zip_sha256": args.expected_zip_sha256.lower() if args.expected_zip_sha256 else None,
        "readme_variant": args.readme_variant,
        "root_inventory": str(args.root_inventory.resolve()) if args.root_inventory else None,
        "rune_inventory": str(args.rune_inventory.resolve()) if args.rune_inventory else None,
        "git_source_review": str(args.git_source_review.resolve()) if args.git_source_review else None,
        "composition_manifest": str(args.composition_manifest.resolve()) if args.composition_manifest else None,
        "expected_usability_input": args.expected_usability_input.lower() if args.expected_usability_input else None,
        "expected_template_location_input": args.expected_template_location_input.lower() if args.expected_template_location_input else None,
        "expected_template_location_tree": args.expected_template_location_tree.lower() if args.expected_template_location_tree else None,
        "expected_device_memory_input": args.expected_device_memory_input.lower() if args.expected_device_memory_input else None,
        "expected_device_memory_tree": args.expected_device_memory_tree.lower() if args.expected_device_memory_tree else None,
        "expected_menu_hint_input": args.expected_menu_hint_input.lower() if args.expected_menu_hint_input else None,
        "expected_menu_hint_tree": args.expected_menu_hint_tree.lower() if args.expected_menu_hint_tree else None,
        "expected_overlay_checker_revision": args.expected_overlay_checker_revision.lower() if args.expected_overlay_checker_revision else None,
        "expected_welcome_successor_revision": args.expected_welcome_successor_revision,
        "expected_welcome_successor_tree": args.expected_welcome_successor_tree,
        "expected_welcome_successor_blob": args.expected_welcome_successor_blob,
        "package_hardening_required": bool(args.require_package_hardening),
        "package_hardening_evidence": str(args.package_hardening_evidence.resolve()) if args.package_hardening_evidence else None,
        "msi": str(args.msi.resolve()) if args.msi else None,
        "expected_msi_sha256": args.expected_msi_sha256,
        "complete_required": bool(args.require_complete),
        "incomplete_skipped_count": incomplete,
        "passed_count": len(passed),
        "failed_count": len(failed),
        "skipped_count": skipped_count,
        "checks": checks,
    }
    write_json(output_dir / "release-verification.json", report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="trusted extracted release package root")
    parser.add_argument("--zip", type=Path, help="exact archive the extraction came from")
    parser.add_argument("--output-dir", type=Path, required=True,
                        help="empty output directory outside the extracted root")
    parser.add_argument("--release-version", default="0.9.1")
    parser.add_argument("--source-revision", required=True,
                        help="exact candidate source revision recorded in manifests")
    parser.add_argument("--profile", default="rizzdaw-0.9.1")
    parser.add_argument("--source-root", type=Path,
                        help="matching source checkout for source/package version consistency")
    parser.add_argument("--run-smoke", action="store_true",
                        help="execute the packaged CLI smoke suite")
    parser.add_argument("--old-cli", type=Path,
                        help="released old CLI executable; enables cross-version compatibility execution")
    parser.add_argument("--upgrade-project", type=Path,
                        help="project fixture for cross-version upgrade/rollback verification")
    parser.add_argument("--examples", type=Path,
                        help="packaged examples directory for compatibility; defaults to ROOT/examples")
    parser.add_argument("--timeout", type=int, default=900,
                        help="per-step timeout in seconds (default 900)")
    parser.add_argument("--strict-warnings", action="store_true",
                        help="pass --strict-warnings to both release-tree audits")
    parser.add_argument("--expected-zip-sha256",
                        help="externally supplied exact sender/provenance SHA-256 for --zip")
    parser.add_argument("--readme-variant",
                        help="packaging -Variant expected in READ-ME-FIRST.md")
    parser.add_argument("--root-inventory", type=Path,
                        help="revision-scoped root dependency inventory JSON")
    parser.add_argument("--rune-inventory", type=Path,
                        help="revision-scoped Rune dependency inventory JSON")
    parser.add_argument("--git-source-review", type=Path,
                        help="technical pinned git-source review JSON corresponding to --rune-inventory")
    parser.add_argument("--composition-manifest", type=Path,
                        help="Windows integrator source-to-result composition manifest JSON")
    parser.add_argument("--expected-usability-input",
                        help="externally accepted exact usability successor input revision")
    parser.add_argument("--expected-template-location-input",
                        help="externally accepted exact template-location successor input revision")
    parser.add_argument("--expected-template-location-tree",
                        help="externally accepted exact template-location successor input tree")
    parser.add_argument("--expected-device-memory-input",
                        help="externally accepted exact device-memory successor input revision")
    parser.add_argument("--expected-device-memory-tree",
                        help="externally accepted exact device-memory successor input tree")
    parser.add_argument("--expected-menu-hint-input",
                        help="externally accepted exact menu-hint successor input revision")
    parser.add_argument("--expected-menu-hint-tree",
                        help="externally accepted exact menu-hint successor input tree")
    parser.add_argument("--expected-overlay-checker-revision",
                        help="externally reviewed exact successor-aware overlay checker revision")
    parser.add_argument("--expected-welcome-successor-revision",
                        help="independently Linux-reviewed exact Welcome successor commit")
    parser.add_argument("--expected-welcome-successor-tree",
                        help="independently Linux-reviewed exact Welcome successor tree")
    parser.add_argument("--expected-welcome-successor-blob",
                        help="independently Linux-reviewed exact Welcome welcome.rs blob")
    parser.add_argument("--require-package-hardening", action="store_true",
                        help="require package-only hardening evidence, normalized PE timestamps, deterministic rebuild accounting, MSI and changelog binding")
    parser.add_argument("--package-hardening-evidence", type=Path,
                        help="producer/QA package hardening evidence JSON using docs/handoff/091-package-hardening-evidence.template.json")
    parser.add_argument("--msi", type=Path,
                        help="exact MSI installer artifact accompanying the portable package")
    parser.add_argument("--expected-msi-sha256",
                        help="externally supplied exact SHA-256 for --msi")
    parser.add_argument("--expected-usability-r3", help=argparse.SUPPRESS)
    parser.add_argument("--require-complete", action="store_true",
                        help="final acceptance mode: require every consolidated verification input and fail if any step is skipped")
    parser.add_argument("--skip", action="append", choices=sorted(ALL_STEPS),
                        help="skip a named step; repeatable")
    args = parser.parse_args()
    try:
        report = verify(args)
    except (OSError, ValueError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    print(f"verify_release_candidate: {'passed' if report['ok'] else 'failed'} "
          f"({report['passed_count']} passed, {report['failed_count']} failed, "
          f"{report['skipped_count']} skipped); report {args.output_dir / 'release-verification.json'}")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
