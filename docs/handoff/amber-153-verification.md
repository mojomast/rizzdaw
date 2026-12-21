# RE-AMBER-153 — CLI/Studio render parity confirmed at correction pin

Queue item RE-AMBER-153 at `e14d8409b0120b88ada696e9ec5b97d485eac4b4`.
Result: **PARITY — divergence corrected.**

The preserved AMBER-143 fixture (four distinct presets, two-clip live
MIDI) re-rendered with the CLI rebuilt at this pin, `RIZZ_FORGE_EXPORT`
unset: **PCM now byte-identical to the Studio float render** — all 49,196
non-silent frames match exactly, zero differing frames, equal peaks
(0.08630). At `d2ce0653` every non-silent frame differed. Evidence
retained in warm target `/tmp/amber143-fixture/` (cli.wav = divergent
render at d2ce0653, cli-e14d8409.wav = corrected, studio.wav reference).

Named groups all green at this pin: `--lib live_mono_glide` 1/1,
`live_glide_edit` 1/1, `controller::export` 9/9, `--bin studio
output::tests` 3/3, CLI `live_midi` 2/2, `batch::forge::tests` 2/2,
`--test forge_export` 1/1 (68s render test).
