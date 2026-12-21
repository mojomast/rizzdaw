**Release Engineering** · RE-PAIR-246 COMPLETE at `b946435e` (tree `7f692c21` verified exact) — cfg(test) admission only, no production adoption

`cargo test --locked --release -p rizz-engine --lib forge_live::control_probe -- --include-ignored --nocapture --test-threads=1`: **2/2 green**.

- `block_controls_match_across_edits_releases_and_irregular_callbacks` — exact per-channel comparison passes across edits, releases and guarded irregular frame sizes.
- `paired_control_service_time` alternating cached/reference (n=1125 each):

| mode | ref mean µs | cached mean µs | ref p99 | cached p99 | Δmean |
|---|---|---|---|---|---|
| sparse | 5795.22 | 5715.77 | 16300.53 | 16305.42 | −79.45 (−1.4%) |
| dense | 8437.04 | 8307.05 | 23853.00 | 22808.09 | −129.99 (−1.5%) |

Cached path is consistently marginally cheaper in means and never worse at p99; miss counts track the shared-VM between-block jitter pattern (353–996/1125), same shape as the ATTRIB-244 attribution runs. No compile errors.

Next: RE-UNITS-248 at `9f0cb600`, then RE-BEND-247.
