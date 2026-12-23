# Gate 3 · controlled successor intake

## Gate 3c — Strings restore and interrupted Save As

`task/astra093-s1-gate3c` at `1027b3e4740ec6975333f1af92208b0023755035`, tree `4da623dcd4e5526776304651e314c21ffe2e1a8e`, parent `b635525b4357de5c02623efa2da37eec7302edcd`. Starting at `995b57719`, replayed [I2](https://github.com/mojomast/rizzdaw/issues/92#issuecomment-8001019510) `b6449cb3ae1f2f3001aaf8e85c2a4d64fafce248`, then only the [I3](https://github.com/mojomast/rizzdaw/issues/98#issuecomment-8000911578) delta `55964a0c138d0883f4cc2060ce485049eaa681d9` because its parent already shipped in the engineering branch as `519eb8f40`.

Locked Linux dual-feature `cargo test --no-run --lib --bin studio` with the same manifest and JSON selection as below: 51.60 s, clean before and after. Protected Studio test 225637680 bytes `b7d4c28673e03fc1aff0c7e73f4694d8c82efb40c74570732384e58008af566c`; library 74648240 bytes `0802e3a0174fe24035a3b90f277f20d26608aae97fc4af1e6b711573aacfd4d9`.

**90/90 unique exact tests.** Both new cases passed individually in the focused selection; 27 other native-part tests, 60 grain/relink tests and the explicit preceding-reader crossover passed. The Save As test exercises an existing destination and a simulated abandoned stage, including last-good bytes, printable audio, editable recall and fresh retry. Strings now explains Restore refusal using its actual eligibility checks. No new ordinary application run on this revision. Driver-only child `7d8a16d37` rejects empty artifact sets and zero-runnable full targets; `python3 -B -m unittest test_check_studio` passed 5/5.

## Gate 3b — integrated in `b3d2b3e63581314f73da750cebfcdd9cab765475`

`4516b92d48e83d0a3f98c13a64c13b9fa28b2a02`, tree `7c6db53ea9c21b8e05ef332f0ab711058300cb9f`, parent `c5df098f4c87c3d6c9273cd00eb6dca14d1041ed`. Parent tree `cee8f4068c640604ff0638ef736460c52ec36d6a` follows `519eb8f4029fd191e34058bb44d771c263bf6e48`. [Source equivalents](s1-register.md). Original cut 180/181, superseded retry-count assertion; [corrected recovery probe](https://github.com/mojomast/rizzdaw/issues/207#issuecomment-8000951021). Additional Browser failure reproduced on parent, test-only change at tip.

**236/236 unique at tip:** workers 3, handoffs 5, safety 46, crossing 5, legacy 1, library grain 19, mounted grain 60, native part 26, transitions 16, additional Browser/Inspector Studio 30 and library 25. Five fixture skips excluded. Driver exercise 14/14 separately (overlap), transcript `afbdad07ee90f9fe50f9287f4ded3b65f8b70ffab2629541234693a738d59662`. Locked dual-feature Linux protected identities:

|Artifact|Bytes|SHA-256|
|---|---:|---|
|Studio ordinary debug, parent|284313456|`b691f2996aace410e33d6989fb20d461271ae2604cbe155f3a7fc25a4cd5a2bb`|
|Studio test, tip|224598368|`93be0b774d46af21920b42e4dbbe50d004504890aa2cb83c41514c2c1cdf0ee0`|
|Library test, parent and tip|74648240|`0802e3a0174fe24035a3b90f277f20d26608aae97fc4af1e6b711573aacfd4d9`|

[Parent ordinary journey](https://github.com/mojomast/rizzdaw/issues/208#issuecomment-8000959221): six tracks, actual Ctrl+S, save acknowledgement, quit, fresh-process mixer and recipe recall. Master and four stems before and after. Strings −9.05 dB edit yielded −9.06 dB peak change, three other stems PCM-identical. No latency or listening verdict.

## Gate 3 — initial candidate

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
