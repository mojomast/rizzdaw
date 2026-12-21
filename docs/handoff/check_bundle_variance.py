#!/usr/bin/env python3
"""RE-BUNDLE-15 deterministic package metadata variance classifier.

Classifies differences between two PE binaries or ZIP packages as
timestamp / ordering / permissions / metadata / payload drift, recursing
into nested ZIPs. Synthetic fixture pairs prove each class is detected
independently and that compound drift is reported completely. The
classifier is read-only: it never normalizes or rewrites shipping bytes.
"""
import argparse
import hashlib
import json
import struct
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CORPUS = ROOT / "docs/handoff/bundle-variance-fixtures"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------
# Synthetic PE builder — minimal well-formed PE32 layout with the exact
# fields reproducibility analysis cares about: COFF TimeDateStamp, optional
# header CheckSum, one .text section with payload bytes.
# ---------------------------------------------------------------------------

def build_pe(payload=b"\x90\x90\xc3", coff_ts=0x66000000, checksum=0x1234, section_name=b".text\x00\x00\x00"):
    dos = bytearray(64)
    dos[0:2] = b"MZ"
    pe_off = 64
    dos[0x3C:0x40] = struct.pack("<I", pe_off)
    coff = bytearray()
    coff += b"PE\x00\x00"
    coff += struct.pack("<HHIIIHH", 0x14C, 1, coff_ts, 0, 0, 0xE0, 0x0102)
    opt = bytearray(0xE0)
    opt[0:2] = struct.pack("<H", 0x10B)
    opt[64:68] = struct.pack("<I", checksum)  # CheckSum field offset in PE32 optional header
    sect = bytearray(40)
    sect[0:8] = section_name
    text_off = pe_off + 4 + 20 + 0xE0 + 40
    struct.pack_into("<IIIIII", sect, 8, len(payload), 0x1000, len(payload), text_off, 0, 0)
    return bytes(dos) + bytes(coff) + bytes(opt) + bytes(sect) + payload


def pe_fields(data):
    """Parse the reproducibility-relevant PE fields. Returns dict or None."""
    if len(data) < 64 or data[:2] != b"MZ":
        return None
    pe_off = struct.unpack("<I", data[0x3C:0x40])[0]
    if pe_off + 24 > len(data) or data[pe_off:pe_off + 4] != b"PE\x00\x00":
        return None
    coff = pe_off + 4
    ts = struct.unpack("<I", data[coff + 4:coff + 8])[0]
    opt_size = struct.unpack("<H", data[coff + 16:coff + 18])[0]
    opt = coff + 20
    checksum = struct.unpack("<I", data[opt + 64:opt + 68])[0] if opt_size >= 0xE0 and opt + 68 <= len(data) else None
    return {"pe_off": pe_off, "coff_timestamp": ts, "opt_checksum": checksum, "opt": opt, "coff": coff}


def diff_pe(a, b):
    """Field-level PE difference classification."""
    fa, fb = pe_fields(a), pe_fields(b)
    if fa is None or fb is None:
        return [("payload", "unparseable PE structure")] if a != b else []
    diffs = []
    if a == b:
        return diffs
    # collect differing byte ranges, then attribute them
    positions = [i for i in range(min(len(a), len(b))) if a[i] != b[i]]
    if len(a) != len(b):
        positions.append(-1)  # length drift marker
    attributed = set()
    def attribute(start, end, kind, what):
        covered = [p for p in positions if start <= p < end]
        if covered or (kind == "payload" and -1 in positions):
            diffs.append((kind, what))
            attributed.update(p for p in covered)
    if fa["coff_timestamp"] != fb["coff_timestamp"]:
        attribute(fa["coff"] + 4, fa["coff"] + 8, "timestamp", f"COFF TimeDateStamp {fa['coff_timestamp']:#x} vs {fb['coff_timestamp']:#x}")
    if fa["opt_checksum"] != fb["opt_checksum"]:
        attribute(fa["opt"] + 64, fa["opt"] + 68, "metadata", f"PE CheckSum {fa['opt_checksum']:#x} vs {fb['opt_checksum']:#x}")
    rest = [p for p in positions if p not in attributed]
    if rest:
        diffs.append(("payload", f"{len(rest)} byte(s) differ outside timestamp/checksum fields"))
    return diffs


# ---------------------------------------------------------------------------
# ZIP analysis — byte-level, order-sensitive, no zipfile normalization.
# ---------------------------------------------------------------------------

def zip_members(data):
    """Parse central directory in stored order. Returns list of member dicts."""
    # find End Of Central Directory (scan backwards for signature)
    sig = b"PK\x05\x06"
    idx = data.rfind(sig)
    if idx < 0:
        raise ValueError("no end of central directory")
    count = struct.unpack("<H", data[idx + 10:idx + 12])[0]
    cd_off = struct.unpack("<I", data[idx + 16:idx + 20])[0]
    members = []
    pos = cd_off
    for _ in range(count):
        if data[pos:pos + 4] != b"PK\x01\x02":
            raise ValueError("corrupt central directory")
        (made, need, flags, method, mtime, mdate, crc, csize, usize,
         nlen, xlen, clen, disk, iattr, xattr, lho) = struct.unpack(
            "<HHHHHHIIIHHHHHII", data[pos + 4:pos + 46])
        name = data[pos + 46:pos + 46 + nlen].decode("utf-8", "replace")
        extra = data[pos + 46 + nlen:pos + 46 + nlen + xlen]
        comment = data[pos + 46 + nlen + xlen:pos + 46 + nlen + xlen + clen]
        # local header: extract payload bytes
        lh = lho
        if data[lh:lh + 4] != b"PK\x03\x04":
            raise ValueError("corrupt local header")
        lnlen, lxlen = struct.unpack("<HH", data[lh + 26:lh + 30])
        lmtime, lmdate = struct.unpack("<HH", data[lh + 10:lh + 14])
        raw = data[lh + 30 + lnlen + lxlen:lh + 30 + lnlen + lxlen + csize]
        if method == 8:
            import zlib
            payload = zlib.decompress(raw, -15)
        elif method == 0:
            payload = raw
        else:
            payload = raw  # unknown method: compare compressed form
        members.append({
            "name": name, "mtime": mtime, "mdate": mdate, "local_mtime": lmtime,
            "local_mdate": lmdate, "crc": crc, "csize": csize, "usize": usize,
            "xattr": xattr, "flags": flags, "method": method,
            "extra": extra, "comment": comment, "payload": payload,
        })
        pos += 46 + nlen + xlen + clen
    return members


def diff_zip(a, b):
    """Classify variance between two ZIP byte strings."""
    ma, mb = zip_members(a), zip_members(b)
    diffs = []
    names_a = [m["name"] for m in ma]
    names_b = [m["name"] for m in mb]
    if names_a != names_b:
        if sorted(names_a) == sorted(names_b):
            diffs.append(("order", f"member order differs: {names_a} vs {names_b}"))
        else:
            diffs.append(("payload", f"member sets differ: {sorted(set(names_a) ^ set(names_b))}"))
    for name in sorted(set(names_a) & set(names_b)):
        x = next(m for m in ma if m["name"] == name)
        y = next(m for m in mb if m["name"] == name)
        if x["payload"] == y["payload"]:
            same = True
        else:
            same = False
        ts_diff = (x["mtime"], x["mdate"], x["local_mtime"], x["local_mdate"]) != (y["mtime"], y["mdate"], y["local_mtime"], y["local_mdate"])
        perm_diff = x["xattr"] != y["xattr"]
        meta_diff = (x["extra"], x["comment"], x["flags"], x["method"]) != (y["extra"], y["comment"], y["flags"], y["method"])
        if same:
            if ts_diff:
                diffs.append(("timestamp", f"{name}: dos time/date fields differ, payload identical"))
            if perm_diff:
                diffs.append(("permissions", f"{name}: external attributes {x['xattr']:#x} vs {y['xattr']:#x}, payload identical"))
            if meta_diff:
                diffs.append(("metadata", f"{name}: extra/comment/flags/method differ, payload identical"))
        else:
            inner = None
            if x["payload"][:4] == b"PK\x03\x04" and y["payload"][:4] == b"PK\x03\x04":
                try:
                    inner = diff_zip(x["payload"], y["payload"])
                except ValueError:
                    inner = None
            if name.lower().endswith((".exe", ".dll")) or (x["payload"][:2] == b"MZ" and y["payload"][:2] == b"MZ"):
                pe = diff_pe(x["payload"], y["payload"])
                if pe and all(k in ("timestamp", "metadata") for k, _ in pe):
                    diffs.append(("timestamp", f"{name}: PE-internal only — " + "; ".join(w for _, w in pe)))
                    continue
                if pe:
                    diffs.append(("payload", f"{name}: PE payload drift — " + "; ".join(f"{k}:{w}" for k, w in pe)))
                    continue
            if inner is not None and inner:
                kinds = sorted({k for k, _ in inner})
                diffs.append((kinds[0] if len(kinds) == 1 else "payload",
                              f"{name}: nested zip — " + "; ".join(f"{k}: {w}" for k, w in inner)))
            else:
                diffs.append(("payload", f"{name}: member payload bytes differ ({len(x['payload'])} vs {len(y['payload'])} bytes)"))
    return diffs


def classify(a, b):
    """Top-level pair classification. Never mutates input."""
    if a == b:
        return {"verdict": "identical", "classes": [], "details": []}
    if a[:4] == b"PK\x03\x04" and b[:4] == b"PK\x03\x04":
        diffs = diff_zip(a, b)
    elif a[:2] == b"MZ" and b[:2] == b"MZ":
        diffs = diff_pe(a, b)
    else:
        diffs = [("payload", "raw byte drift, unrecognized container")]
    classes = sorted({k for k, _ in diffs})
    if not diffs:
        verdict = "identical"
    elif classes == ["timestamp"]:
        verdict = "timestamp-only"
    elif classes == ["order"]:
        verdict = "order-only"
    elif classes == ["permissions"]:
        verdict = "permissions-only"
    elif "payload" in classes:
        verdict = "payload-drift"
    else:
        verdict = "metadata:" + "+".join(classes)
    return {"verdict": verdict, "classes": classes, "details": [f"{k}: {w}" for k, w in diffs]}


# ---------------------------------------------------------------------------
# Synthetic fixture generation
# ---------------------------------------------------------------------------

def build_zip(entries):
    """Build a zip byte-exactly: entries = list of (name, payload, dostime, xattr)."""
    import io
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        for name, payload, dostime, xattr in entries:
            info = zipfile.ZipInfo(name, dostime)
            info.external_attr = xattr
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, payload)
    return buf.getvalue()


T0 = (2024, 1, 1, 0, 0, 0)
T1 = (2024, 6, 15, 12, 30, 0)
EXE = build_pe(payload=b"payload-bytes-A")


def fixtures():
    base_members = [
        ("README.txt", b"release notes\n", T0, 0o100644 << 16),
        ("bin/studio.exe", EXE, T0, 0o100755 << 16),
        ("data/preset.json", b'{"a":1}', T0, 0o100644 << 16),
    ]
    base = build_zip(base_members)
    fx = {}

    # timestamp-only: same payloads+order, different dos timestamps
    fx["timestamp-only"] = (base, build_zip([
        (n, p, T1, x) for n, p, _, x in base_members]), "timestamp-only")

    # order-only: same members, different central/local order
    fx["order-only"] = (base, build_zip([
        base_members[2], base_members[0], base_members[1]]), "order-only")

    # permissions-only: xattr differs
    fx["permissions-only"] = (base, build_zip([
        (n, p, t, (0o100600 << 16) if n == "README.txt" else x) for n, p, t, x in base_members]), "permissions-only")

    # payload drift: one byte inside one member payload
    fx["payload-drift"] = (base, build_zip([
        (n, (b"release-notes\n" if n == "README.txt" else p), t, x) for n, p, t, x in base_members]), "payload-drift")

    # PE-internal timestamp: exe differs only in COFF timestamp
    exe_ts = build_pe(payload=b"payload-bytes-A", coff_ts=0x67000000)
    fx["pe-timestamp-only"] = (base, build_zip([
        (n, (exe_ts if n == "bin/studio.exe" else p), t, x) for n, p, t, x in base_members]), "timestamp-only")

    # PE payload drift: exe differs in payload byte (not timestamp fields)
    exe_payload = build_pe(payload=b"payload-bytes-B")
    fx["pe-payload-drift"] = (base, build_zip([
        (n, (exe_payload if n == "bin/studio.exe" else p), t, x) for n, p, t, x in base_members]), "payload-drift")

    # nested zip mutation: member is itself a zip; inner payload mutates
    inner_a = build_zip([("inner.txt", b"inner-A", T0, 0)])
    inner_b = build_zip([("inner.txt", b"inner-B", T0, 0)])
    outer_a = build_zip([("nested.zip", inner_a, T0, 0)])
    outer_b = build_zip([("nested.zip", inner_b, T0, 0)])
    fx["nested-payload-drift"] = (outer_a, outer_b, "payload-drift")

    # nested timestamp-only inside zip-in-zip
    inner_c = build_zip([("inner.txt", b"inner-A", T1, 0)])
    fx["nested-timestamp-only"] = (outer_a, build_zip([("nested.zip", inner_c, T0, 0)]), "timestamp-only")

    # compound: timestamp + payload — must NOT be reported as timestamp-only
    comp = build_zip([
        ("README.txt", b"release-notes\n", T1, 0o100644 << 16),
        ("bin/studio.exe", EXE, T1, 0o100755 << 16),
        ("data/preset.json", b'{"a":1}', T1, 0o100644 << 16),
    ])
    fx["compound-not-timestamp-only"] = (base, comp, "payload-drift")

    # identical control
    fx["identical"] = (base, base, "identical")
    return fx


def add(checks, code, passed, detail):
    checks.append({"code": code, "status": "passed" if passed else "failed", "detail": detail})
    return passed


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()
    checks = []

    all_files = {}
    for name, (a, b, expected) in fixtures().items():
        # read-only proof: inputs byte-identical before and after classification
        ha, hb = sha256(a), sha256(b)
        result = classify(a, b)
        readonly = sha256(a) == ha and sha256(b) == hb
        verdict_ok = result["verdict"] == expected
        add(checks, f"classify-{name}", verdict_ok and readonly,
            f"verdict {result['verdict']} (expected {expected}); classes {result['classes']}; read-only {'yes' if readonly else 'VIOLATED'}"
            + ("" if verdict_ok else f" details={result['details'][:2]}"))
        all_files[f"{name}/a.zip"] = a
        all_files[f"{name}/b.zip"] = b
        all_files[f"{name}/expected.json"] = (json.dumps({
            "expected_verdict": expected, "produced_verdict": result["verdict"],
            "classes": result["classes"], "details": result["details"],
        }, indent=2) + "\n").encode()

    # independence: PE timestamp variant must not bleed into payload class
    a, b, _ = fixtures()["pe-timestamp-only"]
    r = classify(a, b)
    add(checks, "pe-timestamp-not-payload", "payload" not in r["classes"],
        f"PE timestamp-only variance classified without payload class: {r['verdict']}")

    if args.write:
        for rel, data in all_files.items():
            path = CORPUS / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        add(checks, "write", True, f"wrote {len(all_files)} fixture files")
    else:
        missing, mismatched = [], []
        for rel, data in all_files.items():
            path = CORPUS / rel
            if not path.exists():
                missing.append(rel)
            elif path.read_bytes() != data:
                mismatched.append(rel)
        add(checks, "corpus-bytes-stable", not missing and not mismatched,
            f"{len(all_files)} files" + (f" missing={missing} mismatched={mismatched}" if missing or mismatched else " byte-identical"))

    passed = sum(1 for c in checks if c["status"] == "passed")
    failed = [c for c in checks if c["status"] == "failed"]
    report = {"checker": "check_bundle_variance.py", "total": len(checks), "passed": passed,
              "failed": len(failed), "checks": checks}
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        for c in checks:
            print(f"{'PASS' if c['status'] == 'passed' else 'FAIL'} {c['code']}: {c['detail']}")
        print(f"{passed}/{len(checks)} passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
