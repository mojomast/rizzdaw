# RE-CLOCK-117 — 44.1/48k times at loop boundaries

Queue item RE-CLOCK-117. Arithmetic characterization of the contract
(mirror-level, python checker `check_loop_clock.py`).

**Findings.** Loop lengths in frames are integral at 48 kHz for standard
tempi (120/60 BPM). Non-integral cases exist (e.g. 174 BPM): the per-loop
quantization error is sub-frame (0.41 frames at 44.1k, 0.10 at 48k) and is
**bounded if and only if frame positions are requantized from absolute
integer ticks each loop iteration**. If rounded frames were accumulated
instead, drift would reach 9.4 ms after 1000 loops at 44.1k/174 BPM. The
tick domain itself is integer-exact at every boundary by construction, so
the contract reduces to: never accumulate rounded frame counts across loop
wraps. Scope: arithmetic characterization; no consumer execution this row.
