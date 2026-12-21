# RE-STATE-14 — preset-container migration controls

Queue item RE-STATE-14 (input Z+F, destination Plugin): legacy/current
preset-container migration controls — old program identity, unknown version,
corrupt length, wrong class — with atomic rejection. Result: **PASS 15/15**.

Checker `docs/handoff/check_forge_container_controls.py`; corpus
`docs/handoff/forge-container-controls/`; evidence
`docs/evidence/forge-container-controls-evidence.json`.

Key validation points: both positive containers are **reconstructed
byte-exactly** from the pinned portable states and match the consumer's own
checked-in exchange fixtures hash-for-hash — the format mirror is validated
against real artifacts. Negatives are byte-minimal (1–2 bytes), each rejects
at exactly its intended stage, and positives survive all mutation-targeted
stages (discriminative). Atomicity contract machine-readable per fixture in
`controls.json`; the consumer's own atomicity evidence pattern (params
unchanged after failed restore) is textually pinned at F.

Scope: offline fixtures only; no consumer binary executed by RE.
