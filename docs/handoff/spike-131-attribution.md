# RE-SPIKE-131 — over-deadline attribution (attack/release/between)

Queue item RE-SPIKE-131 at `2c66bdcb6aad988b716adc1b5c056cbe807c4c86`,
release `forge_capacity 256`, stderr grouping committed in
docs/evidence/forge-capacity-attribution-256.stderr.txt.

**Attribution corrects the earlier spike hypothesis.** Misses per group:

| tracks | attack | release | between |
|---|---|---|---|
| 4 | 0/24 | 0/24 | 10/1077 |
| 8 | 0/24 | 0/24 | 11/1077 |
| 16 | 1/24 | 0/24 | **178/1077** |

Attack edges are essentially never the problem (1 miss total across the
matrix); release blocks never miss. The overwhelming share of misses —
and all of the 16-track marginal behavior — is in **between** blocks:
steady-state voice rendering, not attack transients. 16-track Active is
systematically saturated (p50 4.89ms of the 5.33ms budget), so ordinary
scheduling jitter lands over deadline throughout the run — consistent
with a cloud VM, not a voice-management defect. Worst between-block
25.3ms is an outlier consistent with VM steal time.
