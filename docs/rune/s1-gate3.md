# Gate 3 · controlled successor intake

**Cold recall follow-up passed on `6960cca52`.** In an isolated copy the four-track revision recalled phrase `60 64 67 72`, 23.75% position, 18% spray, 28 ms size, density 32/s, 0 st and frames 0–102000. Reprinted `60 63 67 70 72` at 71.25% position and 19% spray. Undo removed only the new take; redo restored it. A fresh process recovered the revised recipe, −5.48 dB gain, −12 dB post-fader send to Return 1 and two-point pan envelope. Editing after reopen worked. Both processes exited 0. The export below predates this remix.

`task/astra093-s1-gate3` `6960cca52569d07a52c892532a6f091c6a2e51d7`, tree `9cdca9035260a0a77bf2e359a541e99e606bb1f7`, parents `d59d16ca7c642867a51aa556ec405ba24f6d6154` and approved `e6b4cd835e9b040c06c66e9b3ecfacf0a3d225cc`. First parent joins `94e621d21` and `87dba14eb`. All original tips preserved. Integration `47771bbfe` differs only in three `docs/rune` records. This supersedes previous isolation holds for this recipe lineage alone. No CP4c evidence transfer.

Rust 1.100.1, Linux, both [pinned locks and features](s1-register.md). Clean before and after. Separate serial `cargo build` and `cargo test --no-run --lib` with `--locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio --message-format=json-render-diagnostics`. An initial disk reserve stop was preserved. Warm build 31.50 s, tests compiled in 45.22 s. Cargo JSON selected by target and test flag. Byte-verified copies:

|Artifact|Bytes|SHA-256|
|---|---:|---|
|Studio ordinary debug|284192784|`f3ade358ae46bb3b856ee196a8810cc52be137807436c369302aa3ea37d7f327`|
|Studio test|224682096|`58e961800b908d134699cae62d708071bbc0d62827c39310b981a7a649729cfa`|
|Library test|74526624|`cc4f2f95aa8b211002f3c190cd454660cab18d6fdcc9995462f789a8ed523d0d`|

**157/157 targeted** after positive `--list` and ignored reconciliation, `--exact --test-threads=1` with private profiles. 46 library save/collection/recovery and queued preview checks including interrupted Save As, failed writer retry, generation collisions and delayed worker publication; 5 Studio relocation/recovery/Inspector/dock tests; 1 legacy reader crossover (`75152e38e`); 19 grain library, 60 grain panel/relink and 26 native part cases. Test transcripts sealed locally. The Ctrl+S handler in this cut is synchronous; the worker test exercises the separated capture and publication protocol.

**Ordinary application:** isolated Xvfb, XTest, null audio. Empty project → nine-note four-bar Forge pattern → Compose and a three-note plucked score → apply and print → save and quit → fresh-process reopen → revise Forge to fourteen notes → printed Strings source into Grains → Scatter, 23.75% position, four-note phrase → print → restore Strings and revise pick 0.483 → 0.331 → apply, reprint, save, export. Both processes exited 0. Master plus three nonempty stems were stereo 48 kHz, 24-bit PCM, 384,000 frames each. App reported −5.96 dBFS master, zero clipped channels. No listening claim. Final cold Grains recall and explicit routing/automation require follow-up. Portal unavailable; manual path entry worked. Strings Apply/Print needed a maximized tab.
