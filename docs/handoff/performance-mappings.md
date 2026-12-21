# RE-PERF-48 — factory performance shortcut verification

Queue item RE-PERF-48 (input O+V, destination Interface). Result:
**PASS 12/12** — `docs/handoff/check_performance_mappings.py`; bucket table
in `docs/evidence/performance-mappings.json`.

Pinned at pin V: WOBBLE_RATES = ["1/4", "1/8", "1/8T", "1/16"];
performance_max examples matrix.1.depth 0.5, filter1.drive 18.

Findings:

- bucket-center positions ((i+0.5)/4) recover their own division exactly;
  endpoint 1.0 clamps into the final bucket, 0.0 the first; exact internal
  boundaries resolve by floor semantics deterministically
- positions outside 0..1 are REJECTED, not clamped (transaction error)
- cleared/custom rate pattern not in WOBBLE_RATES yields NO position —
  controls must not fabricate one
- continuous readout clamps at exactly 1.0 when the destination plain
  value exceeds performance max; the outside_range flag carries the
  distinction
- transaction cancellation restores the exact destination representation;
  unrelated draft edits survive
