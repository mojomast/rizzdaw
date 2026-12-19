# RE-TEMPO-26 — tempo-map MIDI exchange oracle

Queue item RE-TEMPO-26 (input O+N, destination QA). Result: **PASS 11/11** —
`docs/handoff/check_tempo_midi_exchange.py`, machine report
`docs/evidence/tempo-midi-exchange.json`.

Canonical pins from pin N `time.rs`: project PPQ 960, tempo validated
[20,999] BPM, deterministic rounding.

Findings:

- **PPQ rescaling is not drift**: integer-ratio rescale (960↔480) is
  exactly lossless for even project ticks; non-integer file positions exist
  at odd ticks (rescale boundary identified). Measured rescale error is
  bounded ≤1 project tick and flat with distance.
- **Tempo drift signature**: a misplaced tempo event produces timing error
  that is zero before the discontinuity and nonzero beyond it, growing
  linearly within the affected span — structurally distinguishable from
  rescale rounding.
- **Discontinuity survival**: events exactly at a tempo-change tick survive
  round trips with the tempo event co-located; neighbors before/after
  survive; exchange writers must emit tempo before same-tick content events
  (ordering documented in the oracle contract); rescale round trip
  preserves discontinuity co-location exactly.
