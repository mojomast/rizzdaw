# Portable deterministic ZIP repack metadata

**Status:** Draft, 2026-12-18. Integrator approval pending.

## Reason

`scripts/zip_package.py` already fixes entry order, POSIX member names and timestamps. Release Engineering's exact R4 evaluation-artifact probe found one remaining host-dependent metadata field: Python's `ZipInfo.create_system` defaults to `0` on Windows and `3` on Linux. The unmodified Linux repack of `rizzdaw-0.9.1-eval-usability-r4.zip` had the same byte count and payload bytes but differed from the exact artifact solely in that field; forcing `create_system = 0` made the Linux repack byte-identical to the Windows-produced ZIP.

Evidence: `docs/evidence/091-r4-repack-portability-probe.json`.

## Requested change

In the integrator-owned `scripts/zip_package.py`, after constructing each `ZipInfo`, explicitly pin the host-independent metadata field:

```python
info = zipfile.ZipInfo(rel, date_time=FIXED_DATE)
info.compress_type = zipfile.ZIP_DEFLATED
info.create_system = 0
info.external_attr = (0o755 if full is None else 0o644) << 16
```

`0` is the MS-DOS/FAT creator system already present in the verified Windows-produced R4 artifact. Pinning it does not change member names, payload bytes, compression input, timestamps or permissions; it removes the observed Linux/Windows repack difference.

## Compatibility impact

No runtime, serialization, persistence or package-layout change. Existing Windows-produced artifacts already use creator system `0`, so the change preserves current Windows output while making Linux/macOS repacks comparable byte-for-byte. ZIP readers already treat these entries as ordinary portable files.

## Acceptance checks

1. Build/repack a payload on Windows and Linux with the same Python/zlib inputs.
2. Require identical entry order, raw POSIX member names, fixed timestamps, byte counts and SHA-256.
3. Rerun the exact R4 probe or final-candidate deterministic repack: `cmp` must exit 0.
4. Retain raw central-directory backslash validation and payload `SHA256SUMS.txt` verification separately.

This is a packaging hardening request only; it is not release authorization.
