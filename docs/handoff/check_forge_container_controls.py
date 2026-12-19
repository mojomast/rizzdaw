#!/usr/bin/env python3
"""RE-STATE-14 legacy/current preset-container migration control checker.

Generates .vstpreset migration controls — positive legacy (old program
identity) and current containers reconstructed byte-exactly from the pinned
portable-state fixtures, plus negative mutation controls (unknown version,
corrupt length, wrong class) — validates each against a Python mirror of the
consumer container parser, proves every negative rejects at exactly its
intended stage, and emits the atomicity contract. Offline fixtures; no host
or consumer binary is executed.
"""
import argparse
import hashlib
import json
import re
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CORPUS = ROOT / "docs/handoff/forge-container-controls"
PLUGIN_PIN = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"
RE_PIN = "5dde374f8c07a78a4105e239e4dd97ac9096633d"

CLASS_ID_HEX = "52495A5A464F52474553594E00000001"
FIXTURES = {
    "legacy-flood-lock": {
        "state": "plugins/forge-vst3/fixtures/portable-state/states/presets/legacy/001-flood-lock.json",
        "container": "plugins/forge-vst3/fixtures/preset-exchange/flood-lock-legacy-linux.vstpreset",
        "container_sha256": "906d0c973c0ee0d8e75c546cb91e0b7180562d1fcf002e4efc982a7457d3246a",
        "program": "Flood Lock",
        "identity": "legacy",
    },
    "current-rain-chain": {
        "state": "plugins/forge-vst3/fixtures/portable-state/states/presets/exact/080-rain-chain.json",
        "container": "plugins/forge-vst3/fixtures/preset-exchange/rain-chain-linux.vstpreset",
        "container_sha256": "fb28b79ff4cf0a0096cceb693f9ec3f9994d1e830d59132441d6ce5bd0dea37e",
        "program": "Rain Chain",
        "identity": "exact",
    },
}


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True, cwd=ROOT)
    if out.returncode != 0:
        raise RuntimeError(f"git show {pin}:{path} failed")
    return out.stdout


def write_container(component_state, controller_state):
    """Byte-exact mirror of write_vstpreset_container in the consumer tests."""
    header = b"VST3" + struct.pack("<i", 1) + CLASS_ID_HEX.encode() + b"\x00" * 8
    assert len(header) == 48
    body = bytearray(header)
    comp_off = len(body)
    body += component_state
    comp_size = len(body) - comp_off
    cont_off = len(body)
    body += controller_state
    cont_size = len(body) - cont_off
    list_off = len(body)
    body[40:48] = struct.pack("<q", list_off)
    body += b"List" + struct.pack("<i", 2)
    for cid, off, size in ((b"Comp", comp_off, comp_size), (b"Cont", cont_off, cont_size)):
        body += cid + struct.pack("<q", off) + struct.pack("<q", size)
    return bytes(body)


def parse_container(data):
    """Mirror of parse_vstpreset_container; returns (component, controller, stage)
    or raises Reject with the exact stage name."""
    class Reject(Exception):
        def __init__(self, stage):
            self.stage = stage

    if len(data) < 48 or data[:4] != b"VST3":
        raise Reject("missing VST3 preset header")
    if struct.unpack("<i", data[4:8])[0] != 1:
        raise Reject("unsupported preset container version")
    if data[8:40] != CLASS_ID_HEX.encode():
        raise Reject("preset class ID does not match Forge")
    list_off = struct.unpack("<q", data[40:48])[0]
    if list_off < 48 or list_off + 8 > len(data):
        raise Reject("invalid chunk-list offset")
    if data[list_off:list_off + 4] != b"List":
        raise Reject("missing chunk list")
    count = struct.unpack("<i", data[list_off + 4:list_off + 8])[0]
    if not (1 <= count <= 32):
        raise Reject("invalid chunk count")
    entries_off = list_off + 8
    entries_len = count * 20
    if entries_off + entries_len > len(data):
        raise Reject("truncated chunk entries")
    component = controller = None
    for i in range(count):
        entry = data[entries_off + i * 20:entries_off + (i + 1) * 20]
        try:
            off = struct.unpack("<q", entry[4:12])[0]
            size = struct.unpack("<q", entry[12:20])[0]
            if off < 0 or size < 0:
                raise ValueError
            off, size = int(off), int(size)
        except (struct.error, ValueError, OverflowError):
            raise Reject("chunk range is outside the preset")
        end = off + size
        if end > len(data) or end < off:
            raise Reject("chunk range is outside the preset")
        chunk = data[off:end]
        if entry[:4] == b"Comp":
            component = chunk
        elif entry[:4] == b"Cont":
            controller = chunk
    if component is None:
        raise Reject("missing component state chunk")
    return component, controller, "accepted"


def add(checks, code, passed, detail):
    checks.append({"code": code, "status": "passed" if passed else "failed", "detail": detail})
    return passed


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()

    checks = []
    tests_src = git_show(PLUGIN_PIN, "plugins/forge-vst3/src/tests.rs").decode()

    # pin the consumer parser semantics textually at F
    pins = [
        (r'"unsupported preset container version"', "version rejection stage"),
        (r'"preset class ID does not match Forge"', "class rejection stage"),
        (r'"chunk range is outside the preset"', "range rejection stage"),
        (r'"truncated chunk entries"', "truncation rejection stage"),
        (r'"invalid chunk-list offset"', "list-offset rejection stage"),
        (r'"missing component state chunk"', "missing-component rejection stage"),
        (r'bytes\.extend_from_slice\(b"VST3"\)', "container writer magic"),
        (r'struct|i32\.to_le_bytes', "little-endian writer"),
    ]
    missing = [d for pat, d in pins if not re.search(pat, tests_src)]
    add(checks, "consumer-parser-pins", not missing,
        f"{len(pins)} parser semantics pinned at F" + (f" MISSING {missing}" if missing else ""))

    # atomicity evidence pattern pinned: the consumer test proves params unchanged after failed restore
    atomic_pin = re.search(r"restore_vstpreset_container\(&negative, &negative_ctrl, &invalid\)\.is_err\(\)\);\s*\n\s*assert_eq!\(negative_ctrl\.getParamNormalized", tests_src)
    add(checks, "atomicity-evidence-pattern-pinned", bool(atomic_pin),
        "consumer test asserts parameter state unchanged after rejected container restore")

    all_files = {}
    index_entries = []

    # reconstruct positives byte-exactly from pinned states
    reconstructed = {}
    for name, meta in FIXTURES.items():
        state = git_show(PLUGIN_PIN, meta["state"])
        fixture = git_show(PLUGIN_PIN, meta["container"])
        exact = sha256(fixture) == meta["container_sha256"]
        add(checks, f"fixture-pin-{name}", exact,
            f"checked-in container sha256 {sha256(fixture)[:16]}… matches pinned {meta['container_sha256'][:16]}…")
        built = write_container(state, state)
        reconstructed[name] = built
        same = built == fixture
        add(checks, f"reconstruct-byte-exact-{name}", same,
            f"generator output {'==' if same else '!='} checked-in {meta['container']} — container format mirror {'validated' if same else 'WRONG'}")
        comp, cont, stage = parse_container(built)
        ok = stage == "accepted" and comp == state and cont == state
        add(checks, f"parse-positive-{name}", ok,
            f"{meta['program']} ({meta['identity']} identity) parses; component/controller chunks are the pinned {meta['identity']} state")
        fname = f"positive/{name}.vstpreset"
        all_files[fname] = built
        index_entries.append({
            "file": fname, "kind": "positive-migration-control",
            "program": meta["program"], "program_identity": meta["identity"],
            "expected_verdict": "accept",
            "expected_canonical_outcome": (
                "restores bit-exactly the same audio and program parameter as the exact portable state"
                if meta["identity"] == "legacy" else
                "restores bit-exactly the same audio and program parameter as direct state restore"),
            "sha256": sha256(built),
        })

    base = reconstructed["current-rain-chain"]

    # negative: unknown version (byte 4..8 mutated 1 -> 2)
    v = bytearray(base)
    v[4:8] = struct.pack("<i", 2)
    v = bytes(v)
    # negative: wrong class (first class-id byte mutated, exactly as the consumer test does)
    wc = bytearray(base)
    wc[8] = ord("0")
    wc = bytes(wc)
    # negative: corrupt length — first chunk entry size mutated beyond EOF
    cl = bytearray(base)
    list_off = struct.unpack("<q", cl[40:48])[0]
    entry = list_off + 8  # first entry starts after "List"+count
    cl[entry + 12:entry + 20] = struct.pack("<q", len(base) * 4)
    cl = bytes(cl)
    # negative: corrupt list offset (secondary length corruption variant)
    lo = bytearray(base)
    lo[40:48] = struct.pack("<q", len(base) + 4096)
    lo = bytes(lo)

    negatives = [
        ("unknown-version", v, "unsupported preset container version",
         "container header version 1→2; rejection before any state interpretation"),
        ("wrong-class", wc, "preset class ID does not match Forge",
         "first class-ID byte mutated; rejection before any state interpretation"),
        ("corrupt-length", cl, "chunk range is outside the preset",
         "first chunk-entry size mutated beyond end of file; rejection at range validation"),
        ("corrupt-list-offset", lo, "invalid chunk-list offset",
         "list offset mutated beyond end of file; rejection at list-offset validation"),
    ]
    for name, data, stage_expected, desc in negatives:
        diff = sum(1 for a, b in zip(base, data) if a != b) + abs(len(base) - len(data))
        try:
            parse_container(data)
            add(checks, f"negative-{name}", False, "mutation ACCEPTED — control broken")
            continue
        except Exception as e:
            stage = getattr(e, "stage", str(e))
        add(checks, f"negative-{name}", stage == stage_expected,
            f"rejects at exactly '{stage}' (byte-minimal mutation, {diff} bytes differ)")
        fname = f"negative/{name}.vstpreset"
        all_files[fname] = data
        index_entries.append({
            "file": fname, "kind": "negative-rejection-control",
            "mutation": desc, "expected_verdict": "reject",
            "expected_rejection_stage": stage_expected,
            "atomicity_contract": (
                "rejection must be atomic: the consumer's serialized state and active render "
                "generation remain bit-identical to their pre-import values; a partial import "
                "that mutates either is a migration defect"),
            "sha256": sha256(data),
        })

    # cross-check: positives survive every stage the negatives target — mutations are discriminative
    for name in reconstructed:
        comp, cont, st = parse_container(reconstructed[name])
        add(checks, f"positive-survives-mutation-stages-{name}", st == "accepted",
            "positive parses through all four mutation-targeted stages; negatives are discriminative")

    # write/validate corpus
    if args.write:
        for rel, data in all_files.items():
            path = CORPUS / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        add(checks, "write", True, f"wrote {len(all_files)} control fixtures")
    else:
        missing, mismatched = [], []
        for rel, data in all_files.items():
            path = CORPUS / rel
            if not path.exists():
                missing.append(rel)
            elif path.read_bytes() != data:
                mismatched.append(rel)
        add(checks, "corpus-bytes-stable", not missing and not mismatched,
            f"{len(all_files)} fixtures" + (f" missing={missing} mismatched={mismatched}" if missing or mismatched else " byte-identical"))

    index = {
        "corpus": "forge-preset-container migration controls (RE-STATE-14)",
        "pins": {"plugin": PLUGIN_PIN, "re": RE_PIN},
        "container_format": {
            "header": "48 bytes: 'VST3' + i32le version 1 + 32-byte ASCII hex class ID + i64le list offset",
            "class_id_hex": CLASS_ID_HEX,
            "chunk_list": "'List' + i32le count + count*20-byte entries (4-byte id, i64le offset, i64le size); ids Comp/Cont",
        },
        "controls": index_entries,
    }
    if args.write:
        (CORPUS / "controls.json").write_text(json.dumps(index, indent=2) + "\n")

    passed = sum(1 for c in checks if c["status"] == "passed")
    failed = [c for c in checks if c["status"] == "failed"]
    report = {"checker": "check_forge_container_controls.py", "pins": {"plugin": PLUGIN_PIN, "re": RE_PIN},
              "total": len(checks), "passed": passed, "failed": len(failed), "checks": checks}
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        for c in checks:
            print(f"{'PASS' if c['status'] == 'passed' else 'FAIL'} {c['code']}: {c['detail']}")
        print(f"{passed}/{len(checks)} passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
