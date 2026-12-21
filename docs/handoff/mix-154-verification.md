# RE-MIX-154 — direct MIDI alongside shared audio; default vs explicit compatibility flag

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Actual-controller scratch test
(branch untouched) plus real CLI renders of the produced fixture.

**PASS.**

1. Coexistence: project with direct forge live-MIDI track + two audio tracks
   importing the same WAV — save/reopen exact: live slot intact, note intact,
   both audio clips intact, both resolve the same underlying media file.
   (Observed: distinct MediaIds per import even for the same file — both
   entries reference the one file; noted as behavior, not a defect in scope.)
2. CLI renders of the fixture (`render Song.rizz out.wav --range 2`):
   default (no env) and explicit `RIZZ_FORGE_EXPORT=1` produce **byte-identical**
   output (sha256 `e0bb1dd79745b83667bcf096208fca409c46f0bff320fce2d66224f241dc5fdc`),
   non-silent (10.6% nonzero payload bytes) — mixed live-MIDI + audio content
   renders under both modes; `validate` reports `valid`.
