# RE-CATALOG-160 (fallback) — help/plan diagnostics distinguish live MIDI, print, unsupported marker

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Real CLI runs against the
RE-MIX-154 live-MIDI fixture and a print-era `new-song` project. **PASS**
within scope.

- **Live MIDI** (direct forge track, `forge.enabled:true` in inspect):
  `plan` and `apply` of a forge action **succeed** at this pin — revision
  chain intact, output written. Behavior note: this is the integrated-era
  CLI accepting live-MIDI forge edits directly, distinct from the earlier
  print-only refusal era (worth a conscious confirmation that this is the
  intended 0.9.1 contract).
- **Print-era** (instrument synth clips backed by print WAVs): `plan`/`apply`
  succeed; inspect shows `instrument:"synth"` + media-backed clips without a
  forge block — structurally distinguishable in diagnostics.
- **Unsupported marker / wrong target**: forge action against a plain audio
  track refused verbatim **"Convert only editable synth clips on a dedicated
  track"** (exit 64, invalid_action index named). Render-side unverifiable
  live instruments refused verbatim "cannot verify live MIDI instrument on
  {track}" (established contract, still present in source at this pin).

Scope note: `plan`/`inspect` JSON is the diagnostic surface — there is no
separate human-readable catalog output beyond it; distinctions are structural
(forge block presence, instrument/media shape) plus verbatim refusal strings.
