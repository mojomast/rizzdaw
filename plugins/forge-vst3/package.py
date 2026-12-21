#!/usr/bin/env python3
"""Assemble a distributable Forge.vst3 bundle without inventing validation.

The script only packages explicitly supplied module binaries. It checks platform
magic and ABI entry points, parsing the Linux ELF dynamic symbol/dependency
tables exactly rather than scanning binary strings, copies licenses, records
hashes and writes deterministic format-version-2 archives/manifests with
logical paths. Volatile caller-supplied parity-report hashes are kept in
adjacent validation evidence rather than the deterministic artifact manifest.
It never treats packaging or compilation as host compatibility evidence.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import re
import tarfile
import tempfile
import zipfile
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[1]
CLASS_ID = "52495a5a464f52474553594e00000001"
EXPORTS = {
    "linux": [b"GetPluginFactory", b"ModuleEntry", b"ModuleExit"],
    "windows": [b"GetPluginFactory"],
}
MAGICS = {"linux": b"\x7fELF", "windows": b"MZ"}
MODULE_NAMES = {"linux": "Forge.so", "windows": "Forge.vst3"}
OS_SUFFIXES = {"linux": "linux", "windows": "win"}
LINUX_BANNED_DEPENDENCY_PREFIXES = (
    "libasound",
    "libegl",
    "libgdk",
    "libgl",
    "libgtk",
    "libjack",
    "libpipewire",
    "libpulse",
    "libqt",
    "libsdl",
    "libwayland",
    "libx11",
    "libxcb",
)

NOTICE_CRATES = ["blake3", "rustfft", "serde_json", "vst3"]


def validate_notices(path: Path) -> None:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        raise ValueError(f"cannot read third-party notices {path}: {error}") from error
    missing = [
        crate
        for crate in NOTICE_CRATES
        if not re.search(rf"`?{re.escape(crate)} [0-9]", text)
    ]
    if missing:
        raise ValueError(f"third-party notices {path} are missing dependencies {missing}")


def generate_notices(destination: Path) -> None:
    command = [
        "cargo",
        "about",
        "generate",
        "--locked",
        "--fail",
        "--workspace",
        "--output-file",
        str(destination),
        str(REPO / "scripts/notices.hbs"),
    ]
    try:
        result = subprocess.run(
            command,
            cwd=ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
    except OSError as error:
        raise ValueError(f"cannot run cargo-about: {error}") from error
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip().splitlines()
        suffix = f": {detail[-1]}" if detail else ""
        raise ValueError(f"cargo-about failed{suffix}")
    validate_notices(destination)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def source_commit() -> str:
    try:
        out = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=REPO,
            check=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        return out.stdout.strip()
    except Exception:
        return "unknown"


def git_numeric_timestamp(format_string: str) -> int | None:
    try:
        out = subprocess.run(
            ["git", "show", "-s", f"--format={format_string}", "HEAD"],
            cwd=REPO,
            check=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        return int(out.stdout.strip())
    except Exception:
        return None


def source_date_epoch() -> int:
    override = os.environ.get("SOURCE_DATE_EPOCH")
    if override:
        try:
            return max(0, int(override))
        except ValueError:
            pass
    return git_numeric_timestamp("%ct") or 0


def iso_utc(epoch: int) -> str:
    return datetime.fromtimestamp(epoch, timezone.utc).isoformat()


def logical_input_path(path: Path) -> str:
    """Return stable provenance without leaking builder-local absolute paths."""
    try:
        return path.relative_to(ROOT).as_posix()
    except ValueError:
        return "<caller-supplied>"


def plugin_version() -> str:
    try:
        lines = (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
    except OSError as error:
        raise ValueError(f"cannot read plugin Cargo.toml: {error}") from error
    in_package = False
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            in_package = stripped == "[package]"
            continue
        if in_package:
            match = re.fullmatch(r'version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    raise ValueError("plugin Cargo.toml does not declare a package version")


def write_moduleinfo(staging: Path) -> Path:
    version = plugin_version()
    document = {
        "Name": "Forge",
        "Version": version,
        "Factory Info": {
            "Vendor": "RizzDAW",
            "URL": "https://github.com/mojomast/rizzdaw",
            "E-Mail": "",
            "Flags": {
                "Unicode": True,
                "Classes Discardable": False,
                "Component Non Discardable": False,
            },
        },
        "Classes": [
            {
                "CID": CLASS_ID.upper(),
                "Category": "Audio Module Class",
                "Name": "Forge",
                "Vendor": "RizzDAW",
                "Version": version,
                "SDKVersion": "VST 3.8.0",
                "Sub Categories": ["Instrument", "Synth"],
                "Class Flags": 0,
                "Cardinality": 2147483647,
                "Snapshots": [],
            }
        ],
    }
    destination = staging / "Forge.vst3/Contents/Resources/moduleinfo.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    return destination


def archive_mode(path: Path, directory: bool = False) -> int:
    if directory or path.name in MODULE_NAMES.values():
        return 0o755
    return 0o644


def staged_files(staging: Path) -> list[Path]:
    return sorted(
        (path for path in staging.rglob("*") if path.is_file()),
        key=lambda path: path.relative_to(staging).as_posix(),
    )


def write_zip_archive(staging: Path, destination: Path, epoch: int) -> None:
    # ZIP timestamps cannot precede 1980-01-01.
    zip_epoch = max(epoch, 315532800)
    timestamp = datetime.fromtimestamp(zip_epoch, timezone.utc).timetuple()[:6]
    with zipfile.ZipFile(destination, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for path in staged_files(staging):
            relative = path.relative_to(staging).as_posix()
            info = zipfile.ZipInfo(relative, timestamp)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3
            info.external_attr = archive_mode(path) << 16
            archive.writestr(info, path.read_bytes())


def tar_parents(relative: Path) -> list[Path]:
    parents = list(relative.parents)[:-1]
    return list(reversed(parents))


def write_tar_archive(staging: Path, destination: Path, epoch: int) -> None:
    entries: dict[Path, tuple[bool, Path | None]] = {}
    for path in staged_files(staging):
        relative = path.relative_to(staging)
        for parent in tar_parents(relative):
            entries.setdefault(parent, (True, None))
        entries[relative] = (False, path)

    with destination.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=epoch) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for relative in sorted(entries, key=lambda item: item.as_posix()):
                    directory, source = entries[relative]
                    info = tarfile.TarInfo(relative.as_posix())
                    info.mtime = epoch
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    if directory:
                        info.type = tarfile.DIRTYPE
                        info.mode = 0o755
                        info.size = 0
                        archive.addfile(info)
                    else:
                        assert source is not None
                        data = source.read_bytes()
                        info.type = tarfile.REGTYPE
                        info.mode = archive_mode(source)
                        info.size = len(data)
                        archive.addfile(info, io.BytesIO(data))


def module_architecture(platform: str, head: bytes) -> str:
    if platform == "linux":
        machine = int.from_bytes(head[18:20], "little")
        architectures = {0x3E: "x86_64", 0xB7: "aarch64"}
    else:
        pe = int.from_bytes(head[0x3C:0x40], "little")
        if len(head) < pe + 6 or head[pe : pe + 4] != b"PE\0\0":
            raise ValueError("windows module has no valid PE header")
        machine = int.from_bytes(head[pe + 4 : pe + 6], "little")
        architectures = {0x8664: "x86_64", 0xAA64: "arm64"}
    try:
        return architectures[machine]
    except KeyError as error:
        raise ValueError(f"unsupported {platform} module architecture 0x{machine:x}") from error


def elf_u16(data: bytes, offset: int) -> int:
    return int.from_bytes(data[offset : offset + 2], "little")


def elf_u32(data: bytes, offset: int) -> int:
    return int.from_bytes(data[offset : offset + 4], "little")


def elf_u64(data: bytes, offset: int) -> int:
    return int.from_bytes(data[offset : offset + 8], "little")


def elf64_sections(data: bytes) -> list[dict[str, int]]:
    if len(data) < 64 or data[:4] != MAGICS["linux"]:
        raise ValueError("linux module has no valid ELF header")
    if data[4] != 2 or data[5] != 1 or data[6] != 1:
        raise ValueError("linux module must be a little-endian ELF64 object")
    section_offset = elf_u64(data, 0x28)
    entry_size = elf_u16(data, 0x3A)
    count = elf_u16(data, 0x3C)
    if section_offset == 0 or count == 0 or entry_size < 64:
        raise ValueError("linux module has no usable ELF section table")
    if section_offset + count * entry_size > len(data):
        raise ValueError("linux module has a truncated ELF section table")

    sections = []
    for index in range(count):
        offset = section_offset + index * entry_size
        sections.append(
            {
                "type": elf_u32(data, offset + 4),
                "offset": elf_u64(data, offset + 24),
                "size": elf_u64(data, offset + 32),
                "link": elf_u32(data, offset + 40),
                "entsize": elf_u64(data, offset + 56),
            }
        )
    return sections


def elf_section_bytes(data: bytes, section: dict[str, int], what: str) -> bytes:
    end = section["offset"] + section["size"]
    if end > len(data) or end < section["offset"]:
        raise ValueError(f"linux module has a truncated {what} section")
    return data[section["offset"] : end]


def elf_cstring(strings: bytes, offset: int) -> str:
    if offset >= len(strings):
        raise ValueError("linux module has an out-of-range dynamic string")
    end = strings.find(b"\0", offset)
    if end < 0:
        raise ValueError("linux module has an unterminated dynamic string")
    return strings[offset:end].decode("ascii")


def linux_dynamic_abi(data: bytes) -> tuple[list[str], list[str]]:
    sections = elf64_sections(data)
    try:
        dynsym = next(section for section in sections if section["type"] == 11)
        dynamic = next(section for section in sections if section["type"] == 6)
    except StopIteration as error:
        raise ValueError("linux module is missing ELF dynamic symbol/dynamic sections") from error

    for section, what in ((dynsym, "dynamic string"), (dynamic, "dynamic string")):
        if section["link"] >= len(sections):
            raise ValueError(f"linux module has an invalid {what} section link")

    dynsym_data = elf_section_bytes(data, dynsym, "dynamic symbol")
    dynstr_data = elf_section_bytes(data, sections[dynsym["link"]], "dynamic string")
    if dynsym["entsize"] < 24 or len(dynsym_data) % dynsym["entsize"] != 0:
        raise ValueError("linux module has malformed dynamic symbol entries")

    exported = []
    for index in range(len(dynsym_data) // dynsym["entsize"]):
        offset = index * dynsym["entsize"]
        name_offset = elf_u32(dynsym_data, offset)
        info = dynsym_data[offset + 4]
        section_index = elf_u16(dynsym_data, offset + 6)
        if name_offset and section_index != 0 and info >> 4 in (1, 2):
            exported.append(elf_cstring(dynstr_data, name_offset))

    duplicates = sorted({name for name in exported if exported.count(name) > 1})
    if duplicates:
        raise ValueError(f"linux module has duplicate dynamic exports {duplicates}")
    required = sorted(name.decode() for name in EXPORTS["linux"])
    actual = sorted(exported)
    if actual != required:
        missing = sorted(set(required) - set(actual))
        extra = sorted(set(actual) - set(required))
        raise ValueError(
            "linux module dynamic exports do not match the exact VST3 ABI "
            f"(missing {missing}, extra {extra})"
        )

    dynamic_data = elf_section_bytes(data, dynamic, "dynamic")
    dynamic_strings = elf_section_bytes(data, sections[dynamic["link"]], "dynamic string")
    if dynamic["entsize"] < 16 or len(dynamic_data) % dynamic["entsize"] != 0:
        raise ValueError("linux module has malformed dynamic entries")
    needed = []
    for index in range(len(dynamic_data) // dynamic["entsize"]):
        offset = index * dynamic["entsize"]
        tag = elf_u64(dynamic_data, offset)
        value = elf_u64(dynamic_data, offset + 8)
        if tag == 1:
            needed.append(elf_cstring(dynamic_strings, value))

    banned = sorted(
        name
        for name in set(needed)
        if name.lower().startswith(LINUX_BANNED_DEPENDENCY_PREFIXES)
    )
    if banned:
        raise ValueError(f"linux module has direct GUI/audio dynamic dependencies {banned}")
    return actual, sorted(set(needed))


def validate_module(path: Path, platform: str) -> str:
    if not path.is_file():
        raise ValueError(f"{platform} module does not exist: {path}")
    needles = EXPORTS[platform]
    remaining = set(needles)
    overlap = max(len(name) for name in needles) - 1
    tail = b""
    with path.open("rb") as handle:
        head = handle.read(4096)
        if not head.startswith(MAGICS[platform]):
            raise ValueError(f"{platform} module has the wrong binary format: {path}")
        try:
            architecture = module_architecture(platform, head)
        except ValueError as error:
            raise ValueError(f"{path}: {error}") from error
        if platform == "linux":
            try:
                linux_dynamic_abi(path.read_bytes())
            except ValueError as error:
                raise ValueError(f"{path}: {error}") from error
            return architecture
        first = True
        while remaining:
            chunk = head if first else handle.read(1024 * 1024)
            first = False
            if not chunk:
                break
            haystack = tail + chunk
            remaining = {name for name in remaining if name not in haystack}
            tail = haystack[-overlap:]
    if remaining:
        missing = sorted(name.decode() for name in remaining)
        raise ValueError(f"{platform} module is missing exports {missing}: {path}")
    return architecture


def output_path(path: Path) -> Path:
    """Make an output path absolute while preserving its final symlink component.

    Lexical abspath normalization is wrong for `symlink/../name`: the filesystem
    resolves the symlink before the parent traversal. Resolve the parent with
    filesystem semantics, but do not resolve the leaf itself; an output symlink
    must be detected and refused rather than silently retargeted.
    """
    path = Path(path)
    if not path.is_absolute():
        path = Path.cwd() / path
    if path.name in {"", ".", ".."}:
        return path.resolve()
    return path.parent.resolve() / path.name


def input_path(path: Path) -> Path:
    path = Path(path)
    if not path.is_absolute():
        path = Path.cwd() / path
    return path.resolve()


def copy_module(staging: Path, source: Path, platform: str) -> dict:
    architecture = validate_module(source, platform)
    relative = Path(f"Contents/{architecture}-{OS_SUFFIXES[platform]}") / MODULE_NAMES[platform]
    destination = staging / "Forge.vst3" / relative
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)
    return {
        "source": logical_input_path(source),
        "architecture": architecture,
        "bundle_path": str(relative).replace(os.sep, "/"),
        "sha256": sha256(source),
        "bytes": source.stat().st_size,
    }


def replace_output(build_root: Path, output: Path) -> None:
    backup = output.with_name(output.name + ".previous-" + build_root.name.rsplit(".", 1)[-1])
    if output.exists():
        output.rename(backup)
    else:
        backup = None
    try:
        shutil.move(str(build_root), str(output))
    except Exception:
        if backup is not None and not output.exists():
            backup.rename(output)
        raise
    if backup is not None:
        shutil.rmtree(backup)


def copy_text(staging: Path, name: str, text: str) -> None:
    (staging / name).write_text(text, encoding="utf-8", newline="\n")


def readme_text() -> str:
    return f"""Forge VST3 {plugin_version()} alpha

Forge is a 64-bit VST3 instrument. Copy the complete Forge.vst3 directory,
not only the module inside it, into a location scanned by your host:

Linux user install:       ~/.vst3/Forge.vst3
Linux system install:     /usr/lib/vst3/Forge.vst3 or /usr/lib64/vst3/Forge.vst3
Windows system install:   C:\\Program Files\\Common Files\\VST3\\Forge.vst3
Windows user install:     %LOCALAPPDATA%\\Programs\\Common\\VST3\\Forge.vst3

Restart or rescan plug-ins in the host after copying. To uninstall, close the
host, delete the complete Forge.vst3 directory, then restart or rescan.

Requirements and independence:
- A 64-bit VST3 host. Forge is an instrument with stereo output and no audio
  input; the host supplies audio, MIDI, transport and preset/project storage.
- RizzDAW, this source repository, development build directories, project
  files and private assets are not required. Factory presets and editor
  resources are compiled into the module.
- Linux x64 directly requires only the platform C/math/gcc runtime libraries.
  The native editor uses X11 when available; there is no direct audio-device
  or desktop toolkit dependency.
- Windows x64 uses ordinary OS windowing libraries. If a host reports missing
  VCRUNTIME140.dll, install the Microsoft Visual C++ 2015-2022 x64
  Redistributable and rescan.

Stable VST3 class ID: {CLASS_ID.upper()}
See manifest.json for exact module hashes, source provenance and validation
metadata. See RELEASE-NOTES.txt for alpha scope and known limitations.
"""


def release_notes_text() -> str:
    return f"""Forge VST3 {plugin_version()} alpha notes

Scope:
- Canonical RizzDAW Forge synthesizer runtime in an independent VST3 adapter;
  there is no duplicated oscillator/filter/envelope DSP implementation.
- 128 immutable factory presets with exact session-state recall and fail-closed
  malformed-state validation.
- Native editor with Play, Filters, Oscillators, Modulation, Voice, Perform,
  Audition and Output pages.
- Host automation for filter1.cutoff, filter2.cutoff, osc1.pos, osc2.pos,
  osc1.level, osc2.level and glide.time plus wheel, channel pressure and pitch
  bend. Sustain, all-notes-off and panic are exposed as action controls.
- Factory program selection is a stepped list/program-change parameter. It is
  deliberately not host-automatable; old continuous host lanes are tolerated
  only as queue-only eventual input without deterministic offline-render timing.

Known alpha limitations:
- macOS is not included or supported.
- Windows x64 currently has native MSVC build and bounded editor/factory probe
  evidence, not a completed interactive host matrix. Windows QA requires
  separate owner authorization.
- REAPER Linux is the primary real-host target. Other hosts may work, but the
  commercial-host matrix is not complete.
- No CLAP, AU, standalone application, installer, code signing or notarization.
- X11 editor evidence is Linux X11 specific; Wayland-native behavior depends
  on the host's X11 compatibility path. The core-X11 text backend preserves
  ISO-8859-1 text and substitutes ASCII approximations for other Unicode
  punctuation; it is not a full Unicode font stack.
- Package assembly and validator success are evidence only for the exact module
  hashes in manifest.json, not for modified or copied binaries.

Distribution caution: this is a private alpha candidate, not a public release.
Do not redistribute without owner authorization.
"""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux", type=Path, help="Linux libforge_vst3.so to package")
    parser.add_argument("--windows", type=Path, help="Windows forge_vst3.dll to package")
    parser.add_argument("--parity-report", type=Path, help="fresh forge-parity-report.json evidence")
    parser.add_argument(
        "--third-party-notices",
        type=Path,
        help="pregenerated cargo-about THIRD_PARTY_LICENSES.md; generated with cargo-about when omitted",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=ROOT / "target/forge-vst3-dist",
        help="package output directory (replaced only when generated or --force)",
    )
    parser.add_argument("--force", action="store_true", help="replace a non-generated output directory")
    args = parser.parse_args()
    # Make subprocess paths absolute without following output symlinks: replacing
    # a symlink must never mean replacing the directory it points to.
    args.output = output_path(args.output)
    if args.parity_report:
        args.parity_report = input_path(args.parity_report)
    if args.third_party_notices:
        args.third_party_notices = input_path(args.third_party_notices)

    supplied = {"linux": args.linux, "windows": args.windows}
    supplied = {platform: path for platform, path in supplied.items() if path}
    if not supplied:
        parser.error("supply at least one of --linux or --windows")

    if args.output.is_symlink():
        print(f"refusing to replace symlink output directory: {args.output}", file=sys.stderr)
        return 2

    if args.output.exists() and not args.force and not (args.output / ".forge-vst3-package-output").exists():
        print(
            f"refusing to replace non-generated output directory: {args.output}",
            file=sys.stderr,
        )
        return 2

    report = None
    report_hash = None
    if args.parity_report:
        try:
            report = json.loads(args.parity_report.read_text(encoding="utf-8"))
            report_hash = sha256(args.parity_report)
        except (OSError, json.JSONDecodeError) as error:
            print(f"cannot read parity report {args.parity_report}: {error}", file=sys.stderr)
            return 2

    supplied_notices = None
    if args.third_party_notices:
        try:
            validate_notices(args.third_party_notices)
            supplied_notices = args.third_party_notices
        except ValueError as error:
            print(str(error), file=sys.stderr)
            return 2

    args.output.parent.mkdir(parents=True, exist_ok=True)
    build_root = Path(tempfile.mkdtemp(prefix=args.output.name + ".tmp-", dir=args.output.parent))
    try:
        staging = build_root / "staging"
        staging.mkdir()

        modules = {}
        try:
            for platform, path in supplied.items():
                modules[platform] = copy_module(staging, path.resolve(), platform)
            moduleinfo = write_moduleinfo(staging)
        except ValueError as error:
            print(f"package validation failed: {error}", file=sys.stderr)
            return 2

        for license_name in ["LICENSE-APACHE", "LICENSE-MIT"]:
            shutil.copy2(REPO / license_name, staging / license_name)

        notices = build_root / "THIRD_PARTY_LICENSES.md"
        try:
            if supplied_notices:
                shutil.copy2(supplied_notices, notices)
                validate_notices(notices)
                notices_source = "caller_supplied"
            else:
                generate_notices(notices)
                notices_source = "cargo_about_generate"
        except ValueError as error:
            print(f"cannot prepare third-party notices: {error}", file=sys.stderr)
            return 2
        shutil.copy2(notices, staging / "THIRD_PARTY_LICENSES.md")

        validation = {"status": "not_supplied"}
        validation_evidence = {"status": "not_supplied"}
        if report is not None:
            validation = {
                "status": "caller_supplied",
                "report_source_commit": report.get("source_commit"),
                "runtime_fingerprint": report.get("forge_runtime", {}).get("fingerprint"),
                "runtime_revision": report.get("forge_runtime", {}).get("revision"),
                "audio_comparison_count": len(report.get("audio_comparisons", [])),
                "note": "report freshness and execution context remain the caller's responsibility",
            }
            validation_evidence = {
                **validation,
                "report_path": logical_input_path(args.parity_report),
                "report_sha256": report_hash,
            }

        commit = source_commit()
        epoch = source_date_epoch()
        if validation.get("status") == "caller_supplied":
            validation["source_commit_matches_package"] = validation.get("report_source_commit") == commit
            validation_evidence["source_commit_matches_package"] = validation["source_commit_matches_package"]

        manifest = {
            "format_version": 2,
            "plugin": "Forge",
            "vendor": "RizzDAW",
            "vst3_class_id": CLASS_ID,
            "scan_id": f"vst3:{CLASS_ID}",
            "source_commit": commit,
            "source_date_epoch": epoch,
            "source_date_utc": iso_utc(epoch),
            "modules": modules,
            "module_info": {
                "file": "Forge.vst3/Contents/Resources/moduleinfo.json",
                "sha256": sha256(moduleinfo),
            },
            "third_party_notices": {
                "file": "THIRD_PARTY_LICENSES.md",
                "sha256": sha256(notices),
                "source": notices_source,
            },
            "validation": validation,
            "limitations": [
                "package assembly is not host compatibility evidence",
                "Windows MSVC/actual-host validation is authoritative for Windows release",
                "macOS modules, signing and notarization are not included",
            ],
        }
        copy_text(staging, "README.txt", readme_text())
        copy_text(staging, "RELEASE-NOTES.txt", release_notes_text())
        (staging / "manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
        )
        zip_path = build_root / "Forge-vst3.zip"
        tar_path = build_root / "Forge-vst3.tar.gz"
        write_zip_archive(staging, zip_path, epoch)
        write_tar_archive(staging, tar_path, epoch)
        (build_root / "validation-evidence.json").write_text(
            json.dumps(validation_evidence, indent=2) + "\n", encoding="utf-8"
        )
        (build_root / ".forge-vst3-package-output").write_text(
            "generated by forge-vst3 package.py\n", encoding="utf-8"
        )
        replace_output(build_root, args.output)
        print(json.dumps({
            "bundle": str(args.output / "staging/Forge.vst3"),
            "zip": str(args.output / Path(zip_path).name),
            "tar_gz": str(args.output / Path(tar_path).name),
            "manifest": str(args.output / "staging/manifest.json"),
        }, indent=2))
        build_root = None
    finally:
        if build_root is not None and build_root.exists():
            shutil.rmtree(build_root)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
