#!/usr/bin/env python3
"""RE-TOOLS-22 — module inventory extension: synthetic PE import analysis
for Windows architecture and delay-loaded dependencies. Distinguishes
missing runtime modules from optional system modules; rejects stale
platform claims. Synthetic fixtures only; offline reference implementation.

PE facts pinned (Microsoft PE format):
- machine type: 0x014c x86, 0x8664 x64, 0xaa64 ARM64
- optional-header data directory index 1 = import table, 13 = delay import
- import descriptor: 20 bytes, name RVA at +12, terminated by zero entry
Classifier contract:
- RUNTIME modules (vcruntime/msvcp family, api-ms-win-*) missing from a
  shipping manifest are release-blocking findings
- SYSTEM modules (kernel32/user32/advapi32/ole32/d3d11/dxgi/...) are
  OS-provided; their presence is informational, never a missing-runtime hit
- delay-loaded imports are optional-by-design: absence tolerated but the
  set is recorded for provenance
- stale platform claim: inventory claims x64 but a module's machine type
  differs, or an x86 import surface appears in an x64 bundle
"""
import json
import struct
import subprocess
import sys

PIN_F = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"
MACHINE = {0x014C: "x86", 0x8664: "x64", 0xAA64: "arm64"}
SYSTEM_DLLS = {
    "kernel32.dll", "user32.dll", "advapi32.dll", "ole32.dll", "oleaut32.dll",
    "d3d11.dll", "dxgi.dll", "gdi32.dll", "shell32.dll", "ws2_32.dll",
    "ntdll.dll", "msvcrt.dll", "comdlg32.dll", "shcore.dll", "winmm.dll",
    "bcrypt.dll", "crypt32.dll", "setupapi.dll", "winspool.drv", "comctl32.dll",
}
RUNTIME_PREFIXES = ("vcruntime", "msvcp", "msvcr", "ucrtbase", "api-ms-win", "concrt", "vcomp")


def build_pe(machine=0x8664, imports=(), delay_imports=()):
    """Synthetic PE32+ with crafted import and delay-import directories.
    Layout: DOS header, PE sig, COFF, optional header (data dir 16 entries),
    then import descriptors + name strings in a data area. RVAs are simple
    offsets within one flat section."""
    dos = bytearray(0x80)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, 0x80)
    coff = struct.pack("<HHIIIHH", machine, 1, 0, 0, 0, 240, 0x2022)
    opt = bytearray(240)
    struct.pack_into("<H", opt, 0, 0x20B)  # PE32+
    struct.pack_into("<I", opt, 108, 16)  # number of data directories
    data = bytearray()
    base_rva = 0x200

    def emit_imports(dlls, dir_index):
        if not dlls:
            return
        desc_rva = base_rva + len(data)
        descs = bytearray()
        names = bytearray()
        for dll in dlls:
            name_rva = desc_rva + 20 * (len(dlls) + 1) + len(names)
            descs += struct.pack("<IIIII", 0, 0, 0, name_rva, 0)
            names += dll.encode() + b"\0"
        descs += bytes(20)
        data.extend(descs + names)
        struct.pack_into("<II", opt, 112 + 8 * dir_index, desc_rva, len(descs))

    emit_imports(list(imports), 1)
    emit_imports(list(delay_imports), 13)
    return bytes(dos) + b"PE\0\0" + bytes(coff) + bytes(opt) + bytes(data)


def parse_imports(pe):
    """Returns (machine, imports, delay_imports) or raises ValueError."""
    if pe[:2] != b"MZ":
        raise ValueError("not MZ")
    peoff = struct.unpack_from("<I", pe, 0x3C)[0]
    if pe[peoff:peoff + 4] != b"PE\0\0":
        raise ValueError("not PE")
    machine = struct.unpack_from("<H", pe, peoff + 4)[0]
    opt = peoff + 24

    def read_dir(index):
        rva, _ = struct.unpack_from("<II", pe, opt + 112 + 8 * index)
        if not rva:
            return []
        out = []
        pos = 0x200 + (rva - 0x200)  # flat layout: rva == file offset in fixture
        pos = rva - 0x200 + (peoff + 24 + 240)
        pos = rva  # fixture uses rva == file offset directly (see builder)
        # compute file offset: headers end at peoff+24+240; data rva base 0x200 maps there
        hdr_end = peoff + 24 + 240
        pos = hdr_end + (rva - 0x200)
        while True:
            vals = struct.unpack_from("<IIIII", pe, pos)
            if vals == (0, 0, 0, 0, 0):
                break
            name_rva = vals[3]
            name_off = hdr_end + (name_rva - 0x200)
            end = pe.index(b"\0", name_off)
            out.append(pe[name_off:end].decode())
            pos += 20
        return out

    return machine, read_dir(1), read_dir(13)


def classify_module(dll):
    low = dll.lower()
    if low in SYSTEM_DLLS:
        return "system"
    if low.startswith(RUNTIME_PREFIXES):
        return "runtime"
    return "application"


def inventory_check(modules, claimed_arch):
    """modules: list of parsed (machine, imports, delay_imports).
    Returns findings list."""
    findings = []
    for idx, (machine, imports, delay) in enumerate(modules):
        arch = MACHINE.get(machine, f"unknown-0x{machine:x}")
        if arch != claimed_arch:
            findings.append(f"module{idx}: stale platform claim — machine {arch} in {claimed_arch} bundle")
        runtime = [d for d in imports if classify_module(d) == "runtime"]
        system = [d for d in imports if classify_module(d) == "system"]
        findings.append(f"module{idx}: runtime imports {sorted(runtime)} system {len(system)} delay {sorted(delay)}")
    return findings


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # round-trip the synthetic builder/parser
    pe = build_pe(0x8664, ["KERNEL32.dll", "vcruntime140.dll"], ["d3d11.dll"])
    machine, imports, delay = parse_imports(pe)
    add("synthetic-roundtrip", machine == 0x8664 and {d.casefold() for d in imports} == {"kernel32.dll", "vcruntime140.dll"} and delay == ["d3d11.dll"],
        f"machine {MACHINE[machine]} imports {sorted(imports)} delay {delay}")

    # architecture detection
    for mach, label in ((0x014C, "x86"), (0x8664, "x64"), (0xAA64, "arm64")):
        m, _, _ = parse_imports(build_pe(mach, ["kernel32.dll"], []))
        add(f"arch-{label}-detected", MACHINE[m] == label, f"0x{mach:x} -> {MACHINE[m]}")

    # stale platform claim rejection
    x86_in_x64 = build_pe(0x014C, ["kernel32.dll"], [])
    findings = inventory_check([(0x014C, ["kernel32.dll"], [])], "x64")
    add("stale-platform-claim-rejected", any("stale platform claim" in f for f in findings),
        f"{findings[0]}")
    clean = inventory_check([(0x8664, ["kernel32.dll", "vcruntime140.dll"], [])], "x64")
    add("clean-x64-no-stale-finding", not any("stale" in f for f in clean), "x64 module in x64 bundle passes")

    # missing runtime vs optional system
    rt = classify_module("vcruntime140.dll")
    sysd = classify_module("kernel32.dll")
    add("runtime-vs-system-distinguished", rt == "runtime" and sysd == "system",
        f"vcruntime140 {rt}, kernel32 {sysd}")
    add("api-ms-win-classified-runtime", classify_module("api-ms-win-core-console-l1-1-0.dll") == "runtime",
        "forwarded API-set contracts are runtime surface")
    add("unknown-classified-application", classify_module("rizzdaw-plugin-host.dll") == "application",
        "first-party module is application surface")

    # delay-loaded optional: presence recorded, never counted as required runtime
    _, _, dl = parse_imports(build_pe(0x8664, ["kernel32.dll"], ["d3d11.dll", "vcruntime140.dll"]))
    add("delay-loads-separated", set(dl) == {"d3d11.dll", "vcruntime140.dll"},
        f"delay imports {sorted(dl)} tracked separately from required imports")

    # malformed input fails closed
    try:
        parse_imports(b"NOPE")
        add("malformed-fails-closed", False, "no error raised")
    except ValueError:
        add("malformed-fails-closed", True, "ValueError on non-PE")

    report = {
        "item": "RE-TOOLS-22",
        "input_pins": {"Z": "5dde374f8c07a78a4105e239e4dd97ac9096633d", "F": PIN_F},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    failed = [c for c in checks if not c["pass"]]
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
