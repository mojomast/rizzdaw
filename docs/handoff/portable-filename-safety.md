# RE-PATH-18 — portable preset filename safety

Queue item RE-PATH-18 (input Z, destination both hosts). Result:
**PASS 13/13** — `docs/handoff/check_portable_filename_safety.py`, machine
report `docs/evidence/portable-filename-safety.json`.

Deterministic resolver contract (reference implementation, proposed for
both hosts): NFC-normalize; replace Windows-invalid characters and C0
controls; strip trailing dots/spaces; escape reserved device names
(CON/PRN/AUX/NUL/COM1-9/LPT1-9, case-insensitive, with or without
extension); empty fallback `preset`; 64-char cap; collision resolution by
smallest free ` (n)` suffix compared case- AND NFC-insensitively; sorted
input enumeration makes output enumeration-order-independent; pure mapping
function — never overwrites existing on-disk names.

Validated: reserved-name escaping incl. case variants deduplicated;
trailing-dot/space aliases deduplicated; invalid characters replaced;
case-collision determinism and order independence; Unicode NFC/NFD
canonical-equivalent inputs cannot overwrite each other; existing-file
protection skips taken suffixes; empty/control-only fallback; length cap
with suffix; idempotence on clean names.
