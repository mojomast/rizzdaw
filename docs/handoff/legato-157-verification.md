# RE-LEGATO-157 — manual glide, M7 automation, unrelated edits across reopen and preset replacement

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Actual-controller scratch test
(branch untouched). **PASS.**

1. Manual glide via numeric SetPatchValue (`glide.time` 0.71) + unrelated edit
   (`filter1.drive` 0.33): accepted.
2. Select-typed `glide.trigger` refuses numeric SetPatchValue verbatim:
   **"set.glide.trigger: invalid value"** — numeric-only contract confirmed.
3. M7 automation via rack macro lane (2 points): **exact across save/reopen**,
   patch json bitwise identical (glide + unrelated edits retained).
4. Preset replacement semantics: macro7 automation lane **points survive**
   replacement (2 points retained); manual patch edits do **not** — the
   replacement patch wholesale supersedes them (glide no longer present in
   patch json). This matches the in-product test expectation
   (`macros[6]` takes the replacement preset's value) — documented semantics,
   not a defect.
