"""Run an exact-pin reproducible Forge Linux package preflight.

This orchestration is Release Engineering evidence automation only. It does not
claim host compatibility, Windows/MSVC reproducibility, signing, notarization,
or realtime performance.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

TOOL = "preflight_forge_package"
SCHEMA_VERSION = 1
HEX40 = re.compile(r"^[0-9a-f]{40}$")
SCRIPT_DIR = Path(__file__).resolve().parent
RELEASE_REPO_ROOT = SCRIPT_DIR.parent.parent


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run(command, cwd, timeout=300):
    started = datetime.now(timezone.utc)
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=timeout)
    ended = datetime.now(timezone.utc)
    return {
        "command": " ".join(str(part) for part in command),
        "cwd": str(cwd),
        "exit_code": result.returncode,
        "duration_seconds": round((ended - started).total_seconds(), 2),
        "stdout_tail": result.stdout[-2000:],
        "stderr_tail": result.stderr[-2000:],
    }


def git(worktree, *args):
    result = subprocess.run(["git", "-C", str(worktree), *args], capture_output=True, text=True, timeout=30)
    if result.returncode != 0:
        raise ValueError(f"git {' '.join(args)} failed: {result.stderr.strip()}")
    return result.stdout.strip()


def file_info(path):
    return {"bytes": path.stat().st_size, "sha256": sha256_file(path)}


def display_path(path):
    try:
        return path.resolve().relative_to(RELEASE_REPO_ROOT).as_posix()
    except ValueError:
        return str(path)


def logical_input_path(path, root):
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return "<caller-supplied>"


def count_local_path_strings(module):
    result = subprocess.run(["strings", str(module)], capture_output=True, text=True, timeout=30)
    if result.returncode != 0:
        raise ValueError(f"strings failed for {module}: {result.stderr.strip()}")
    return sum(1 for line in result.stdout.splitlines() if line.startswith(("/home/", "/tmp/")))


def zip_member_bytes(zip_path, suffix):
    with zipfile.ZipFile(zip_path) as archive:
        for name in archive.namelist():
            if name.endswith(suffix):
                return archive.read(name)
    raise ValueError(f"ZIP does not contain member ending {suffix}")


def package_once(plugin_root, module, parity_report, output):
    command = [
        sys.executable,
        "package.py",
        "--linux",
        str(module),
        "--output",
        str(output),
    ]
    if parity_report:
        command.extend(["--parity-report", str(parity_report)])
    return run(command, plugin_root, timeout=120)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--forge-worktree", type=Path, required=True)
    parser.add_argument("--compare-worktree", type=Path, help="optional second clean exact-pin worktree")
    parser.add_argument("--expected-source-revision", required=True)
    parser.add_argument("--parity-report", type=Path)
    parser.add_argument("--output-json", type=Path)
    parser.add_argument("--package-report-output", type=Path, help="optional persistent copy of the check_forge_package JSON report")
    parser.add_argument("--package-module-outside-root", action="store_true", help="package a copy of the module outside the plugin root so its logical provenance is <caller-supplied>")
    parser.add_argument("--stage-parity-report-target", action="store_true", help="stage the parity report at target/forge-parity-report.json during packaging, restoring any pre-existing file afterward")
    parser.add_argument("--sender-provenance-inputs", action="store_true", help="compatibility alias for --package-module-outside-root plus --stage-parity-report-target")
    parser.add_argument("--require-moduleinfo", action="store_true", help="require canonical moduleinfo metadata in package acceptance checks")
    parser.add_argument("--work-dir", type=Path, help="temporary parent directory; default is system temp")
    args = parser.parse_args()

    errors = []
    if not HEX40.fullmatch(args.expected_source_revision):
        errors.append("expected source revision is not a full lowercase 40-character commit hash")
    primary = args.forge_worktree.resolve()
    secondary = args.compare_worktree.resolve() if args.compare_worktree else None
    worktrees = [primary] + ([secondary] if secondary else [])
    if len(set(worktrees)) != len(worktrees):
        errors.append("primary and comparison worktrees must be different paths")
    parity_report = args.parity_report.resolve() if args.parity_report else None
    if parity_report and not parity_report.is_file():
        errors.append(f"parity report does not exist: {parity_report}")
    if (args.stage_parity_report_target or args.sender_provenance_inputs) and not parity_report:
        errors.append("requested parity-report staging requires --parity-report")

    source_tree = None
    tool_provenance = {}
    try:
        tool_provenance = {
            "revision": git(RELEASE_REPO_ROOT, "rev-parse", "HEAD"),
            "tree": git(RELEASE_REPO_ROOT, "rev-parse", "HEAD^{tree}"),
            "script_dirty": bool(git(RELEASE_REPO_ROOT, "status", "--porcelain", "--", str(Path(__file__).resolve().relative_to(RELEASE_REPO_ROOT)))),
        }
    except (OSError, ValueError) as error:
        tool_provenance = {"error": str(error)}
    for worktree in worktrees:
        try:
            head = git(worktree, "rev-parse", "HEAD")
            tree = git(worktree, "rev-parse", "HEAD^{tree}")
            status = git(worktree, "status", "--porcelain")
            if head != args.expected_source_revision:
                errors.append(f"{worktree} HEAD {head} does not match expected revision")
            if status:
                errors.append(f"{worktree} is not clean: {status[:300]}")
            source_tree = tree
        except (OSError, ValueError) as error:
            errors.append(str(error))

    report_metadata = {}
    if parity_report and not errors:
        try:
            report = json.loads(parity_report.read_text(encoding="utf-8"))
            report_metadata = {
                "bytes": parity_report.stat().st_size,
                "sha256": sha256_file(parity_report),
                "source_commit": report.get("source_commit"),
                "runtime_fingerprint": report.get("forge_runtime", {}).get("fingerprint"),
                "runtime_revision": report.get("forge_runtime", {}).get("revision"),
                "audio_comparison_count": len(report.get("audio_comparisons", [])),
            }
            if report.get("source_commit") != args.expected_source_revision:
                errors.append("parity report source_commit does not match expected revision")
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"cannot read parity report: {error}")

    commands = []
    modules = {}
    artifacts = {}
    checks = {}
    package_input_mode = None
    temp_parent = args.work_dir.resolve() if args.work_dir else None
    if temp_parent:
        temp_parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="forge-preflight-", dir=temp_parent) as tmp:
        tmp_path = Path(tmp)
        if not errors:
            for label, worktree in zip(("primary", "comparison"), worktrees):
                plugin_root = worktree / "plugins" / "forge-vst3"
                output = plugin_root / "target" / "reproducible" / "libforge_vst3.so"
                build = run(["bash", "scripts/reproducible-build.sh", str(output)], plugin_root, timeout=300)
                build["label"] = label
                commands.append(build)
                if build["exit_code"] != 0:
                    errors.append(f"reproducible build failed in {label} worktree")
                    continue
                if not output.is_file():
                    errors.append(f"reproducible build did not produce {output}")
                    continue
                modules[label] = file_info(output)
                modules[label]["absolute_home_tmp_path_strings"] = count_local_path_strings(output)
                modules[label]["path"] = str(output)

        if len(modules) == 2:
            same = modules["primary"]["sha256"] == modules["comparison"]["sha256"] and modules["primary"]["bytes"] == modules["comparison"]["bytes"]
            checks["cross_checkout_module_byte_identity"] = same
            if not same:
                errors.append("primary/comparison reproducible modules differ")
        elif modules:
            checks["cross_checkout_module_byte_identity"] = None

        if modules and not any(build["exit_code"] != 0 for build in commands):
            module = Path(modules["primary"]["path"])
            package_module = module
            package_report_input = parity_report
            module_outside_root = args.package_module_outside_root or args.sender_provenance_inputs
            stage_report_target = args.stage_parity_report_target or args.sender_provenance_inputs
            package_input_mode = f"module={'outside-plugin-root' if module_outside_root else 'in-plugin-root'};report={'target/forge-parity-report.json' if stage_report_target else 'caller-input'}"
            if module_outside_root:
                package_module = tmp_path / "sender-module.so"
                shutil.copy2(module, package_module)
            if stage_report_target and parity_report:
                package_report_input = primary / "plugins" / "forge-vst3" / "target" / "forge-parity-report.json"
                package_report_input.parent.mkdir(parents=True, exist_ok=True)
            package_results = []
            package_dirs = [tmp_path / "package-a", tmp_path / "package-b"]
            staged_report_restore = None
            try:
                if stage_report_target and parity_report and package_report_input != parity_report:
                    if package_report_input.is_symlink():
                        raise ValueError(f"refusing to replace symlink parity report: {package_report_input}")
                    backup = None
                    if package_report_input.exists():
                        backup = tmp_path / "original-staged-parity-report.json"
                        shutil.copy2(package_report_input, backup)
                    staged_report_restore = (package_report_input, backup)
                    shutil.copy2(parity_report, package_report_input)
                for output_dir in package_dirs:
                    result = package_once(primary / "plugins" / "forge-vst3", package_module, package_report_input, output_dir)
                    package_results.append(result)
                    commands.append(result)
                    if result["exit_code"] != 0:
                        errors.append(f"package assembly failed for {output_dir}")
            except (OSError, ValueError) as error:
                errors.append(f"cannot stage sender parity report: {error}")
            finally:
                if staged_report_restore:
                    staged_report, backup = staged_report_restore
                    if backup:
                        shutil.copy2(backup, staged_report)
                    else:
                        staged_report.unlink(missing_ok=True)
            if package_results and all(result["exit_code"] == 0 for result in package_results):
                names = ["Forge-vst3.zip", "Forge-vst3.tar.gz", "staging/manifest.json", "validation-evidence.json"]
                artifacts = {}
                for name in names:
                    first = package_dirs[0] / name
                    second = package_dirs[1] / name
                    key = name.replace("Forge-vst3.", "").replace("staging/", "").replace(".", "_").replace("-", "_")
                    if first.is_file() and second.is_file():
                        artifacts[key] = file_info(first)
                        artifacts[key]["repeat_byte_identical"] = first.read_bytes() == second.read_bytes()
                        if not artifacts[key]["repeat_byte_identical"]:
                            errors.append(f"repeated package output differs: {name}")
                    elif name != "validation-evidence.json":
                        errors.append(f"expected package output missing: {first}")
                zip_path = package_dirs[0] / "Forge-vst3.zip"
                if zip_path.is_file():
                    try:
                        module_payload = zip_member_bytes(zip_path, "/Forge.so")
                    except (OSError, ValueError, zipfile.BadZipFile) as error:
                        errors.append(f"cannot inspect packaged Linux module: {error}")
                        artifacts["packaged_module"] = {"error": str(error)}
                    else:
                        artifacts["packaged_module"] = {
                            "bytes": len(module_payload),
                            "sha256": hashlib.sha256(module_payload).hexdigest(),
                        }
                    moduleinfo_payloads = []
                    for package_dir in package_dirs:
                        candidate = package_dir / "Forge-vst3.zip"
                        try:
                            moduleinfo_payloads.append(zip_member_bytes(candidate, "Contents/Resources/moduleinfo.json"))
                        except (OSError, ValueError, zipfile.BadZipFile):
                            moduleinfo_payloads.append(None)
                    if all(payload is not None for payload in moduleinfo_payloads):
                        artifacts["moduleinfo_json"] = {
                            "bytes": len(moduleinfo_payloads[0]),
                            "sha256": hashlib.sha256(moduleinfo_payloads[0]).hexdigest(),
                            "repeat_byte_identical": moduleinfo_payloads[0] == moduleinfo_payloads[1],
                        }
                        if not artifacts["moduleinfo_json"]["repeat_byte_identical"]:
                            errors.append("repeated package moduleinfo.json output differs")

                if (module_outside_root or stage_report_target) and zip_path.is_file():
                    try:
                        manifest_payload = json.loads(zip_member_bytes(zip_path, "manifest.json"))
                        evidence_payload = json.loads((package_dirs[0] / "validation-evidence.json").read_text(encoding="utf-8"))
                        provenance = {
                            "module_source": manifest_payload.get("modules", {}).get("linux", {}).get("source"),
                        }
                        expected_provenance = {
                            "module_source": "<caller-supplied>" if module_outside_root else "target/reproducible/libforge_vst3.so",
                        }
                        if parity_report:
                            provenance["report_path"] = evidence_payload.get("report_path")
                            expected_provenance["report_path"] = (
                                "target/forge-parity-report.json"
                                if stage_report_target
                                else logical_input_path(package_report_input, primary / "plugins" / "forge-vst3")
                            )
                        artifacts["package_input_provenance"] = provenance
                        checks["package_input_provenance_preserved"] = provenance == expected_provenance
                        if not checks["package_input_provenance_preserved"]:
                            errors.append(f"package input provenance was not preserved: {provenance}")
                    except (OSError, ValueError, json.JSONDecodeError, zipfile.BadZipFile) as error:
                        checks["package_input_provenance_preserved"] = False
                        errors.append(f"cannot validate package input provenance: {error}")

                archive_report = tmp_path / "archive-report.json"
                archive = run([sys.executable, "-B", str(SCRIPT_DIR / "check_archive_integrity.py"), str(zip_path), "--json", str(archive_report)], SCRIPT_DIR, timeout=60)
                commands.append(archive)
                checks["archive_integrity_exit_zero"] = archive["exit_code"] == 0
                if archive["exit_code"] != 0:
                    errors.append("archive integrity checker failed")

                package_report = tmp_path / "forge-package-report.json"
                matrix = primary / "plugins" / "forge-vst3" / "fixtures" / "portable-state" / "matrix.json"
                fixture_root = matrix.parent
                package_check_command = [
                    sys.executable,
                    "-B",
                    str(SCRIPT_DIR / "check_forge_package.py"),
                    "--zip",
                    str(zip_path),
                    "--matrix",
                    str(matrix),
                    "--fixture-root",
                    str(fixture_root),
                    "--expected-source-revision",
                    args.expected_source_revision,
                ]
                if args.require_moduleinfo:
                    package_check_command.append("--require-moduleinfo")
                package_check_command.extend(["--json", str(package_report)])
                package_check = run(package_check_command, SCRIPT_DIR, timeout=60)
                commands.append(package_check)
                checks["package_matrix_exit_zero"] = package_check["exit_code"] == 0
                if package_report.is_file():
                    checks["package_matrix_report_sha256"] = sha256_file(package_report)
                    checks["package_matrix_report_bytes"] = package_report.stat().st_size
                    if args.package_report_output:
                        destination = args.package_report_output.resolve()
                        if destination.exists():
                            errors.append(f"refusing to overwrite existing package report: {destination}")
                        else:
                            destination.parent.mkdir(parents=True, exist_ok=True)
                            shutil.copy2(package_report, destination)
                            checks["package_matrix_report"] = display_path(destination)
                if package_check["exit_code"] != 0:
                    errors.append("Forge package/matrix checker failed")

                negative = run([
                    sys.executable,
                    "-B",
                    str(SCRIPT_DIR / "check_forge_package.py"),
                    "--zip",
                    str(zip_path),
                    "--expected-source-revision",
                    "0" * 40,
                ], SCRIPT_DIR, timeout=60)
                negative["label"] = "wrong-source negative control"
                commands.append(negative)
                checks["wrong_source_negative_control"] = negative["exit_code"] != 0 and "forge-source-commit-binding" in negative["stdout_tail"]
                if not checks["wrong_source_negative_control"]:
                    errors.append("wrong-source negative control did not fail as expected")

        def strip_private(command):
            return {
                "command": command["command"],
                "exit_code": command["exit_code"],
                "duration_seconds": command["duration_seconds"],
                "label": command.get("label"),
            }

        evidence = {
            "schema_version": SCHEMA_VERSION,
            "tool": TOOL,
            "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
            "source_revision": args.expected_source_revision,
            "source_tree": source_tree,
            "tool_provenance": tool_provenance,
            "scope": "independent Linux reproducible Forge package preflight only; not host compatibility evidence",
            "forge_worktree": str(primary),
            "compare_worktree": str(secondary) if secondary else None,
            "validation_report": report_metadata or None,
            "package_input_mode": package_input_mode,
            "require_moduleinfo": args.require_moduleinfo,
            "commands": [strip_private(command) for command in commands],
            "modules": modules,
            "artifacts": artifacts,
            "checks": checks,
            "errors": errors,
            "ok": not errors,
        }
        if args.output_json:
            output = args.output_json.resolve()
            if output.exists():
                print(f"refusing to overwrite existing evidence JSON: {output}", file=sys.stderr)
                return 2
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(json.dumps({"ok": not errors, "errors": errors, "artifacts": artifacts}, indent=2, sort_keys=True))
        return 0 if not errors else 1


if __name__ == "__main__":
    raise SystemExit(main())
