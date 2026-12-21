"""Receiver-side acceptance verification for the single private RizzDAW 0.9.2 RC1 Windows ZIP.

Independent of the producing machine: verifies the transferred artifact's
container integrity, payload coverage, provenance labels, license notices and
repack reproducibility. Native PE execution/version smoke is out of scope here
(Windows-only); this harness covers everything verifiable cross-platform.

Usage:
    python receiver_verify_092.py <candidate.zip> \
        --expect-commit <sha> --expect-tree <sha> --expect-date <iso> \
        [--expect-variant rc1] [--checker PATH] [--zip-tool PATH]

Exit 0 = accept; exit 1 = reject (first mismatch printed per section).
"""
import argparse
import hashlib
import os
import subprocess
import sys
import tempfile
import zipfile

FIXED_TIME = (2026, 1, 1, 0, 0, 0)
REQUIRED_ROOT = [
    "LICENSE-MIT",
    "LICENSE-APACHE",
    "READ-ME-FIRST.md",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_LICENSES_RUNE.md",
    "SHA256SUMS.txt",
    "studio.exe",
    "rizzdaw.exe",
    "rizzdaw-cli.exe",
]
REQUIRED_DIRS = ["docs", "examples"]

failures = []


def check(ok, label, detail=""):
    print(("PASSED" if ok else "FAILED") + f": {label}" + (f" — {detail}" if detail and not ok else ""))
    if not ok:
        failures.append(label)
    return ok


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_zip_container(zip_path):
    with zipfile.ZipFile(zip_path) as z:
        bad = z.testzip()
        check(bad is None, "zip-crc", f"first bad entry: {bad}")
        names = z.namelist()
        folded = {n.casefold() for n in names}
        check(len(names) == len(folded), "zip-unique-names", f"{len(names) - len(folded)} case-folded duplicates")
        bad_entries = []
        for e in z.infolist():
            n = e.filename
            if ("\\" in n or ":" in n or e.date_time != FIXED_TIME
                    or any(p in ("", ".", "..") for p in n.removesuffix("/").split("/"))):
                bad_entries.append(n)
        check(not bad_entries, "zip-entry-hygiene", f"{len(bad_entries)} bad entries e.g. {bad_entries[:1]}")
        times = {e.date_time for e in z.infolist()}
        check(times == {FIXED_TIME}, "zip-fixed-times", f"distinct times: {sorted(times)[:3]}")
        return len(names)


def verify_payload(root):
    # 1. required inventory
    missing = [n for n in REQUIRED_ROOT if not os.path.isfile(os.path.join(root, n))]
    check(not missing, "inventory-required-files", f"missing: {missing}")
    missing_dirs = [d for d in REQUIRED_DIRS if not os.path.isdir(os.path.join(root, d))]
    check(not missing_dirs, "inventory-required-dirs", f"missing: {missing_dirs}")

    # 2. SHA256SUMS coverage and integrity (CRLF-tolerant)
    sums_path = os.path.join(root, "SHA256SUMS.txt")
    rows = {}
    if os.path.isfile(sums_path):
        with open(sums_path, "rb") as fh:
            for line in fh.read().decode("utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                digest, rel = line.split(None, 1)
                rows[rel.strip()] = digest.lower()
    listed = set(rows)
    on_disk = set()
    for base, dirs, files in os.walk(root):
        for f in files:
            full = os.path.join(base, f)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            if rel != "SHA256SUMS.txt":
                on_disk.add(rel)
    missing_rows = sorted(on_disk - listed)
    extra_rows = sorted(listed - on_disk)
    check(not missing_rows, "sha256sums-coverage-missing", f"unlisted files: {missing_rows[:3]} ({len(missing_rows)})")
    check(not extra_rows, "sha256sums-coverage-extra", f"phantom rows: {extra_rows[:3]} ({len(extra_rows)})")
    mismatches = []
    for rel, expect in rows.items():
        full = os.path.join(root, rel)
        if os.path.isfile(full) and sha256(full) != expect:
            mismatches.append(rel)
    check(not mismatches, "sha256sums-integrity", f"altered: {mismatches[:3]} ({len(mismatches)})")
    return rows


def verify_names_fingerprint(root, expect_fp=None):
    names = []
    for base, dirs, files in os.walk(root):
        dirs.sort()
        for f in sorted(files):
            names.append(os.path.relpath(os.path.join(base, f), root).replace(os.sep, "/"))
    names.sort()  # case-sensitive POSIX, files only, no directory entries
    blob = "".join(n + "\n" for n in names).encode("utf-8")  # LF after each including last
    fp = hashlib.sha256(blob).hexdigest()
    print(f"INFO: names-fingerprint {fp} files {len(names)}")
    if expect_fp:
        check(fp == expect_fp, "names-fingerprint", f"got {fp}")


def verify_provenance(root, args):
    path = os.path.join(root, "READ-ME-FIRST.md")
    if not os.path.isfile(path):
        check(False, "provenance-readme-present")
        return
    doc = open(path, encoding="utf-8").read()
    expectations = [
        (args.expect_commit, "provenance-commit"),
        (args.expect_tree, "provenance-tree"),
        (args.expect_date, "provenance-date"),
        ("RizzDAW 0.9.2", "provenance-version-label"),
        (f"Variant: {args.expect_variant}", "provenance-variant"),
        ("Not a public release.", "provenance-private-label"),
    ]
    for needle, label in expectations:
        if needle:
            check(needle in doc, label, f"missing {needle!r}")


def verify_notices(root, args):
    checker = args.checker
    if not checker or not os.path.isfile(checker):
        check(False, "notices-checker-available", "check_rune_notices.py not found")
        return
    r = subprocess.run([sys.executable, "-B", checker, root, "--desktop-092"],
                       capture_output=True, text=True)
    check(r.returncode == 0, "notices-desktop-092", (r.stdout + r.stderr).strip().splitlines()[-1] if r.returncode else "")
    legacy = os.path.join(root, "THIRD_PARTY_LICENSES.md")
    if os.path.isfile(legacy):
        text = open(legacy, encoding="utf-8", errors="replace").read()
        check("midir 0.11.2" in text, "notices-legacy-midir-row")
        check("Patrick Reisert" in text, "notices-legacy-midir-attribution")


def verify_repack(root, args):
    zip_tool = args.zip_tool
    if not zip_tool or not os.path.isfile(zip_tool):
        print("SKIPPED: repack-comparison — zip_package.py not supplied")
        return
    with tempfile.TemporaryDirectory() as td:
        repack = os.path.join(td, "repack.zip")
        r = subprocess.run([sys.executable, "-B", zip_tool, root, repack], capture_output=True, text=True)
        if r.returncode != 0 or not os.path.isfile(repack):
            check(False, "repack-runs", r.stderr.strip()[:120])
            return
        # Container-level equality: entry names, order, CRCs and sizes.
        with zipfile.ZipFile(args.zip_path) as za, zipfile.ZipFile(repack) as zb:
            ia, ib = za.infolist(), zb.infolist()
            same = (len(ia) == len(ib)
                    and all(x.filename == y.filename and x.CRC == y.CRC and x.file_size == y.file_size
                            and x.date_time == y.date_time for x, y in zip(ia, ib)))
            check(same, "repack-container-equality",
                  "entry count/order/crc/size/time mismatch vs original")
            raw_same = sha256(args.zip_path) == sha256(repack)
            print(f"INFO: raw-bytes-identical={raw_same} (container equality is the acceptance criterion;"
                  " raw bytes depend on zlib level/details of the producing environment)")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("zip_path")
    ap.add_argument("--expect-commit")
    ap.add_argument("--expect-tree")
    ap.add_argument("--expect-date")
    ap.add_argument("--expect-variant", default="rc1")
    ap.add_argument("--checker")
    ap.add_argument("--zip-tool")
    ap.add_argument("--expect-names-fp")
    args = ap.parse_args()

    print(f"receiver verification: {args.zip_path}")
    print(f"archive sha256: {sha256(args.zip_path)}  size: {os.path.getsize(args.zip_path)}")
    verify_zip_container(args.zip_path)
    with tempfile.TemporaryDirectory() as td:
        with zipfile.ZipFile(args.zip_path) as z:
            z.extractall(td)
        verify_payload(td)
        verify_names_fingerprint(td, args.expect_names_fp)
        verify_provenance(td, args)
        verify_notices(td, args)
        verify_repack(td, args)
    print(f"verdict: {'REJECT' if failures else 'ACCEPT'} ({len(failures)} failures)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
