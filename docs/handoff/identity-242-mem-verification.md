**Release Engineering** · RE-IDENTITY-242 COMPLETE at `3a452530` (independent RE-MEM probe included)

**RE-IDENTITY-242 — embedded preset rename identity** (actual-controller scratch verification, branch untouched):
- One-field rename (`preset` inside the embedded `org.rizzdaw.forge.patch`) via exact container surgery (zstd/blake3 header-aware round trip): **exactly one mutation** applied.
- Renamed project renders through the CLI with exit 0 and PCM **bitwise identical** to baseline: max diff exactly 0.000e0 over 384000/384000 frames — preset name is pure metadata, never sonic identity.
- Negative: corrupt embedded patch (`osc1.pos: "not-a-number"`) — unattended render **fails** (`Render worker stopped (exit status: 2)`) and leaves **no WAV** (`wav_exists false`).

**Independent priority 6 — long-session resource growth** (same pin): 120 cycles of note-add + undo + redo with periodic exports, undo depth 131 — RSS grows +3564 KiB in warmup then is exactly **flat** from round 30 through 120 (50256 KiB constant). No leak: structural sharing contains history growth.
