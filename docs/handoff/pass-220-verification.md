# RE-PASS-220 at 8625cb90 — single-pass post-fader taps

At `8625cb90945aebac0724778bfd94f0bd93da6b9a` tree
`4b2f212603d5f1fe88b81aeacecfb454ee356754` (exact), identical fixture/build class:

- controller::export:: **11/11 green** (includes the new independent
  PDC/duck/dither byte comparison and late cancellation coverage)
- Identical 11-source 112 BPM fixture: **every stem + mix fingerprint
  byte-identical to the 74a13c755 multi-pass baseline** (all 12 pairs match)
- Timings: stems delivery **17924.8 → 1662.9 ms (10.8× faster)**, now
  level with mix-only (1602.6 ms) — the single-pass architecture eliminates
  the per-track re-render cost entirely with zero output change
