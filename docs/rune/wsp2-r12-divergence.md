# Studio history disposition at CP4

This register covers all 20 Studio divergences in the pre-CP4 branch census. Compare the **recorded tips** with CP4 `70ed83ca6`, not moving heads. The initial census used merge-base paths against CP3c; multiple merge bases on historical branches make counts unsuitable for determining feature equivalence. Review included commit subjects, tree and source comparisons, and the [prior contributor inventory](wsp2-pr/README.md). Risk is the risk of importing the branch as a whole. Owners below are review responsibilities, not changes to authorship. Preserve all refs.

**Decision:** import none wholesale. Rechecking all 186 distinct histories against CP4 using the union of every merge base (nine ambiguous cases) returned the same 20 differing Studio histories. All 20 pins matched the original census. A matching function name is a lead, not an executable result. No branch decision awards a qualification pass.

|Branch under `task/`|Tip|Owner / risk|Disposition and evidence|
|---|---|---|---|
|091-rc4-combined-probe|`bd8689972`|Release / low|Retain as evidence. Regression `425b0ebe6` is present in `studio/session.rs`.|
|astra093-audio-retire|`4dc351b42`|Audio / high|Integrated `f30bc97c8`, `2ef4ec011`; keep later ownership guard `441087ff7`.|
|astra093-r10-red|`bb275efe3`|Studio QA / low|All ten nonmerge subjects represented. Pan regressions moved to `mix/mounted_tests.rs`.|
|astra093-r11-check|`56208fcf7`|Mixer QA / low|Integrated `4516ff443`, `c03758bd0` including undo invalidation.|
|astra093-strip-consumer|`4a770f2bd`|Mixer / low|Stereo strip consumer integrated `a68a9da1e`.|
|astra093-wsp2-drum-check|`a353f3d68`|Drum QA / low|Integrated `88dbf944f`, `e08f30563`, `525829e73`.|
|astra093-wsp2-layout-check|`ca3cf6169`|Workspace / low|Integrated `cc1888760`, `b09aa9f00`; retain current approved-exit flush.|
|astra093-wsp2-r10-check|`27eef0fb7`|Recovery QA / medium|**Missing test coverage.** Adapt cross-process sibling recovery from `273d7378b`, `31477ff39`, `27eef0fb7` to #170. Preserve new generation checks.|
|astra093-wsp2-release-drag-check|`ec86fd32c`|Forge / low|Integrated `9224660cd`, `bd402c2d9`.|
|astra093-wsp2-wheel-check|`bcbdfb21e`|Forge / low|Integrated `1d086f334`, `9b889a515`, `b9130b67e`.|
|forge-studio-playable|`7c09d69e4`|Forge and Editor / high|Retry focus superseded at `0c8c38715`; ratchet, chain-rest and strum present. Compare remaining score, patch and macro-lane material by provenance and audio under #105. No blanket patch replacement.|
|mac-native-studio|`db39b66d5`|Mac UI / medium|Keep selective native UI/demo port. #13 native titlebar clearance and Command hints need macOS execution.|
|macos-studio|`ff0e4bff0`|Mac platform / high|**Missing Darwin VST3 lifecycle and staging.** Review `f73574f97`/`ff0e4bff0` separately for native parity. WAV protection already at `d14bcbe09`.|
|man-rune-ui|`12a74571a`|Strings and Accessibility / medium|Native panel supersedes preview. Review U15–21 test parity and articulation disclosure from `74ac2a555`, `5d09b1539` under #94/#164.|
|rune-musician-flow|`a31698697`|Studio and Editor / medium|Paper Kites present. 94 of 96 added function names found, including related relocated Browser coverage. Retain for manual journey comparison; do not reapply the old flow.|
|rune-r7-checks|`abddc07b7`|Notes QA / low|Historical postimages accounted for. Run current #19 instead.|
|rune-r7-editor|`09a3bdf58`|Editor / medium|All 61 added names present. Retain current split and rehearsal implementations.|
|rune-r7-research|`620765c04`|DSP, Engine and Media / high|**Unintegrated experimental work.** Beatcut mailbox/crop, tailcut return-clock and oscillator research at `af9823663`, `d926fcc93`, `620765c04`. Future design and RT review, outside CP4.|
|studio-mac-review|`6bd3fbb11`|Mac and Release / medium|Demo Save As superseded. Linux journey `24f11b073` replaced by `5dbfe5dde`. Retain native verification responsibility.|
|workspace-chrome-093|`dc5a5ddd3`|Workspace and Accessibility / medium|**Missing preview tests/semantics** `musician_flow` and `navstop`. Compare `e85daa933`, `dc5a5ddd3` with mounted production behavior under #164 before selective adaptation. Avoid a second workspace state.|

Immediate CP4 implications: test sibling recovery and focus/navigation directly. Do not infer missing production behavior from absent old test files. Native Mac lifecycle is a separate platform gate. Historical DSP work does not justify changing the qualification source or its pins.
