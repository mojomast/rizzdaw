# S1 integration dashboard · 2026-12-23 16:50 UTC

**Current engineering baseline:** `47771bbfee17269755bda5ad1b73ae1d9b8c1d85` contains [Gate 3](s1-gate3.md) `6960cca52` with only dashboard and register differences. Kyle approved controlled Granular intake. New async and redock candidate `519eb8f40` under test. Historical decisions below are scoped to their original cuts.

[Operational board](https://github.com/users/mojomast/projects/1/views/2) · [assignments and exact base keys](s1-packets.md) · [ownership and conflict register](s1-register.md). All four hosts started per Kyle. Confirm a checkout only from a worker receipt or a published topic. Counts refer to accepted queue rows; reconcile overlapping previous evidence before running more tests. At three actionable rows left replenish from existing cards.

|Host · issue|Assigned base / last direct evidence|Done / left|First receipt due → next|
|---|---|---|---|
|RE1 · [#35](https://github.com/mojomast/rizzdaw/issues/35#issuecomment-7999239313)|C confirmed [ordinary](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7997878252) and [21/21](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7997891774). [Follow-up](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7999935454): tested media identity, Stop, both drum tests and exact repeat floor passed.|2/8 Q2, Q6; 6 open or partial|[Q1 visible-state ownership, Q3–Q5 gaps](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7999961969). No AT-SPI nodes on Linux. Keep moved media excluded. Astra owns admission.|
|RE2 · [#186](https://github.com/mojomast/rizzdaw/issues/186#issuecomment-8000941133)|C baseline; S `devin/1798041197-e1-rt-measurement` `ce6f1ae6c78441c369ba40d5d9e92d129b934439`, push requested. 256-frame misses reproduced, host steal correlated, causality open.|E1 received + 7|E2 retirement pressure → E3 ownership. Detector work test-only.|
|PRODUCER · [#140](https://github.com/mojomast/rizzdaw/issues/140#issuecomment-7999205705)|C audit acknowledged; [redirect to S](https://github.com/mojomast/rizzdaw/issues/140#issuecomment-7999247240), topic `task/s1-producer-p1` pending confirmation.|0/8|P1 drums-only Copy/Variation, undo, reopen and PCM → P2 velocity.|
|INSTRUMENTS · [#98](https://github.com/mojomast/rizzdaw/issues/98#issuecomment-8000911578)|G `e6b4cd835` integrated. S child `b767f078a` staged; `task/s1-instruments-i3-strings-restore` `55964a0c138d0883f4cc2060ce485049eaa681d9` author 94/94, review delta only.|I1 and I3 received; I2 + I4–8 open|[Browser/Inspector](https://github.com/mojomast/rizzdaw/issues/89#issuecomment-8000747387) 58 pass, 1 failed, 5 fixture skips. I2 interruption and I4 next.|
|Lucas · [#14](https://github.com/mojomast/rizzdaw/issues/14#issuecomment-8000876853)|Koto Harp `4b0011c41a1ab5eabb6d8452a157fb4df2d0c2d3` → Velvet Chamber `301667c79521f25b8ec98289c96a7b6e4f9fb5b0` stacked upstream. Author 5/5 and 4/4.|2 in review; 9 remaining|#69 `feat/rizzdaw-69-dsp-validation`, #51–53 ready. AWK retains plugin #16.|

[RE1 confirmed Q1 and Q3–Q5 underway](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-8000622682). [PRODUCER status requested](https://github.com/mojomast/rizzdaw/issues/140#issuecomment-8000420159); no verified S checkpoint yet.

## Astra delivery review

|Issue · branch under `task/astra093-s1-`|Commit|Evidence and next decision|
|---|---|---|
|#205 `verify205` → `fixture205`|`15b5f11f0` → `3a243bc0f`|4/4 gate tests. S preflight 11.07 s: rustfmt found 53 files. CP4c smoke 3/4: unusable ALSA default. Local cargo-deny found off PATH; [desktop graph checks passed](https://github.com/mojomast/rizzdaw/issues/205#issuecomment-7999735701) in 2.37 s offline. Eight tests use isolated Afterglow copies. Root hooks and CI pending.|
|[#206 `plan206`](https://github.com/mojomast/rizzdaw/blob/725fb7a8a/docs/rune/s1-consolidation.md)|`725fb7a8acc79fe3c4c7d00ad63d89543e03adff`|Nine exact ranges checked; 720 commits. Review incrementally; final movement awaits qualification and Kyle.|
|#204 `publish204b`|`4bbf796bf`|Supersedes `68e22f26d` after substitution review. 4/4 standalone GNU Linux checks. Only private-stage project publication eligible; Windows, public WAV, backups, checkpoints and real removable media remain open.|
|#207 #208 `save207`|`7c38c0b268363ef7c54bbf3c920a4456f925c6f4`|Confirmed synchronous save and unbounded siblings. Names and prior-byte reuse already improved. Run growth, interference, timing and recovery probes before changing retention or publication.|
|#164 `workspace164`|`e2f0e609123d3bb53aa707961be52b8196e43e15`|Dock toolbar grouping formatted; verify keyboard, active descendant, floating lifecycle and original 25 vs 24 traversal failure.|
|#21 #30 `media-inspector`|`87dba14eba28d809b663b2671a3d1b93a250a21f`|Separate combined replay assigned to INSTRUMENTS. No G intake.|

**Gate 1** `task/astra093-s1-gate1` at `2bc87db8f7a91fb0d56aecd9ff4859529d63b083` combines the verification driver, publication, save probes and dock changes on S in that order. Staging only. Windows, physical audio, repository-wide gates and musician acceptance remain separate.

Gate 1 failed after 324.25 s: E0277 in the new dock test, `Page` lacks Debug. **Gate 2** `task/astra093-s1-gate2` at `c628069dad53cce5be2f905d2b0ba061718fa4d8` includes the corrected assertion, eight fixture fixes and `worker208` (`1368ac3ee`), excluding #204. Warm dependencies, changed source: 69.89 s, 4/4 exact tests. Transcript SHA-256 `88c077735b17e96dc91341f277151764fea2cf1fb51cb7e882ff4120e553859e`. UI save remains synchronous. Classic Mixer `redock` (`3c69608fc`) is separate from Studio and requires its own root test.

Gate 2 extended: save 16/16 including competing writer recovery and delayed worker success across edits, different-session refusal, undo/redo and resave. Studio 10/10 including both dock tests at the original 24-stop limit and all eight isolated example fixtures. Clean checkout. Growth probe failed separately on an invalid fixed-audio tempo change; `94e621d21` substitutes 100 unique track renames. Preserved binaries at `c628069da` (bytes, SHA-256):

- Library 73,789,928 `8e6d8b9cd454a7cce89b31e9eb2886123e879117b23915181aa80363d05e01d2`.
- Studio 223,691,280 `b8350e5d651ff776d893ee26445faa3ae5c1ddebb48c406813c6287d968640a4`.

**Gate 2 follow-up** `94e621d217761353880c2d2fa147262c9f544aac`: 4/4 smoke in 64.84 s including warm-cache compilation; unchanged Studio executable. [Growth replay](https://github.com/mojomast/rizzdaw/issues/207#issuecomment-7999995067) confirmed 100 backups for 100 edits, all reopened with media; clean save added none. [Guarded-save replay](https://github.com/mojomast/rizzdaw/issues/208#issuecomment-7999995674) median 0.976 / 206.074 / 7297.277 ms over seven runs each (Linux tmpfs, debug test, synthetic small / 1 MiB / 32 MiB). Next: background lifecycle, pending edits and failure recovery. Windows latency outstanding. Library 73,789,408 bytes SHA-256 `e1ad423a40b529b91503ac3196ca1b723bfc0a1c4ebfe7ffebafff5a88472c44`.
