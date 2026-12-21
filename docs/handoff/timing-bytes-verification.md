# RE-TIMING-124 + RE-BYTES-120 — release forge_capacity probe

Queue items at `87df5f011250b21c16c36fa1ddc6188a118bc382`
(task/rune-live-integration), release build, `forge_capacity 256`,
1125 measured blocks per cell after 1s warmup. Full CSV in
`docs/evidence/forge-capacity-256.csv`.

**RE-TIMING-124** — load percent of the 5.33ms block deadline at 48k/256:

| tracks | Idle | Active | Sustained |
|---|---|---|---|
| 4 | 2.8% | 22.7% | 12.2% |
| 8 | 4.2% | 37.6% | 24.4% |
| 16 | 8.2% | 80.5% | 49.1% |

Over-deadline blocks: 4-active 14/1125 (p99 8.9ms — attack-edge spikes),
8-active 1, 8-sustained 2, 16-active **323/1125** (p50 already 5.0ms —
systematically marginal), 16-sustained 1. Scaling is linear in track
count; 16 active tracks is the marginal boundary at 256 frames on this
cloud VM. All internal contract checks passed throughout (no lost
sustain, no dropped events, no invalid samples, idle silent).

**RE-BYTES-120** — resident budget: process peak RSS 28,544 kB for the
complete 9-cell sweep (4/8/16 × idle/active/sustained) in one process —
upper bound dominated by the 16-track generation. Scope honesty: the
harness runs all counts serially in one process, so per-count RSS
separation was not measurable without modifying the example; the
per-track generation cost is constant (fixed lanes/voices), and total
retained state scales linearly, so the 4/8/16 split is approximately
proportional within the shared process overhead.
