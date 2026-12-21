# Round 3 verification — GLIDE-144 / APPLY-145 / MODE-151

Pin `f72f0b13ed5d472999f64e55122a29a51b649857` (glide/mode) and
`d2ce0653`-era CLI binary (apply; provenance noted). Scratch tests,
branch untouched.

**RE-MODE-151 (fallback) ANSWERED from loader source** —
crates/rizz-engine/src/forge_patch.rs: accepted voice modes are exactly
`poly`, `mono`, `legato` at string key `mode`; `glide.time` is normalized
×2 seconds (1.42s = 0.71); `glide.trigger` toggle always/legato;
`glide.type` toggle time/rate.

**RE-GLIDE-144 verbatim boundaries + inconclusive comparison**:
- `SetPatchValue` is numeric-only normalized: literal 1.42 rejected
  verbatim **"Forge control must be 0–1"**.
- `mode` is string-valued and therefore unreachable through the
  controller SetPatchValue surface; `add_note` does not expose duration,
  so overlap/slur construction is limited at this surface.
- The numeric glide 0 vs 1.0 studio-export comparison produced
  byte-identical renders — INCONCLUSIVE, not evidence of an inert glide:
  without mono mode and controlled overlap the slur path may simply not
  be engaged. Admission boundary documented; a proper check needs either
  the CLI string-set path (see APPLY-145) or duration-capable note entry.

**RE-APPLY-145 verbatim rejection** — integration-era CLI (`d2ce0653`
binary) `apply` on the direct multi-clip live project:
**"Edited or unavailable Forge compatibility print"** (error code
invalid_action index 0). Direct-era projects are refused by the
compatibility-print batch path at this binary revision; whether the
current pin softens this is unverified (binary predates f72f0b13).
