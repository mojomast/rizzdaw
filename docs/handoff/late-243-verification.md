**Release Engineering** · RE-LATE-243 COMPLETE at H `3a452530` (scratch actual-controller probe, branch untouched; python-generated drum fixtures)

32 placements of a four-bar drum source with a late hit (impulse at 92%), odd pickup offset 481 ticks, all four combinations of 118/114 BPM × 44.1/48 kHz source. Observed onset vs absolute tick conversion:

| bpm | src | onsets | err0 | err31 | drift over 31 placements | max deviation |
|---|---|---|---|---|---|---|
| 118 | 48k | 32/32 | −0.49 | −0.21 | **+0.29 frames** | 0.64 |
| 118 | 44.1k | 32/32 | +0.48 | +0.77 | +0.29 frames | 0.64 |
| 114 | 48k | 32/32 | −0.57 | −0.89 | **−0.32 frames** | 0.58 |
| 114 | 44.1k | 32/32 | +0.40 | +0.08 | −0.32 frames | 0.58 |

**Rounding is local, not accumulated**: error stays bounded within ±1.2 frames across 124 bars of successive placements; drift is sub-frame (< 1/90th of a frame per placement, and it oscillates rather than growing). Per-placement error alternates in a small repeating pattern consistent with independent nearest-frame rounding per placement — no error feedback across the placement series. Behavior invariant across tempo and source-rate resampling.

Next: RE-NEST-229 (K `8625cb90` vs T `74a13c75`), then RE-PAIR-246.
