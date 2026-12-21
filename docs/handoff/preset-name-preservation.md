# RE-PORTNAME-29 — preset display-name preservation

Queue item RE-PORTNAME-29 (input O+I, destination both hosts). Result:
**PASS 22/22** — `docs/handoff/check_preset_name_preservation.py`, machine
report `docs/evidence/preset-name-preservation.json`.

Contract: the FILENAME is sanitized per the RE-PATH-18 resolver; the
DISPLAY NAME inside the payload is metadata and round-trips byte-exactly
regardless of filename mangling; import restores the display name from the
payload, never the filename.

Verified:

- byte-exact preservation across combining marks (NFD input), reserved
  roots, trailing dots, overlong names, path separators, non-BMP
- stable repeated export: same input → same filename, including Unicode
- combining-mark canonicalization: NFC and NFD inputs yield the SAME
  filename (canonical NFC fold) while payloads preserve each input's exact
  bytes — no silent normalization of metadata
- case aliases: casefold-colliding names resolve distinctly, deterministic
  ` (n)` suffix progression, re-export decisions stable given the same
  directory state
- reserved roots: filename escaped while display name `CON` survives
  byte-exactly in the payload
