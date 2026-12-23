# #40 / #92 · isolated Granular correction replay

Owner INSTRUMENTS, verifier Astra. Candidate `task/grain-v1d-qual-fixes`, `e6b4cd835e9b040c06c66e9b3ecfacf0a3d225cc`, tree `a8fd04f92be21cbb02d47464483ef3aac6068dca`, parent `1f3381e9e83cfad897537c1b3a5fb330f7f160b3`. [Initial adversarial failures](https://github.com/mojomast/rizzdaw/issues/40#issuecomment-7999788865) · [delivery](https://github.com/mojomast/rizzdaw/issues/40#issuecomment-8000048987). No schema intake pending Kyle's decision.

Clean detached Linux checkout, Rust 1.100.1, both locks per [register](s1-register.md), pre/post HEAD/tree/parent, tracked and untracked status checked. `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib --bin studio --no-run` (offline, 68.30 s with warm dependencies). Cargo JSON selected both fresh test targets on cached second invocation. Separate byte-verified protected copies, SHA-256:

|Artifact|Bytes|Digest|
|---|---:|---|
|Studio test|225295576|`8feb3bfe58ae3cbd071f9b81714be0a65a47113c883be7146fd88ddad4ec5575`|
|Library test|74288816|`e36799e98d29a12f13e7f2a5f1844f3d462ca159c64133871b2143d72af2dc28`|

Discovered via `--list` and `--list --ignored`; required exact counts before invocation with `--exact --test-threads=1` and fresh private profiles. Sealed transcript SHA-256:

|Selection|Passed|Digest|
|---|---:|---|
|Studio `grain_panel::`, `relink::` nonignored|60/60|`0d454940ee35909fe1318dab55a329b22ab680ce7035a83454a8ba8da9abe4c4`|
|Library `controller::manifold::grain_voice::`, `controller::relink::` nonignored|19/19|`f10aa7898bf6be0fd6a3ae9b335556865b50237c73b4dde8e3659dddc9e966f6`|
|Studio `grain_recipe_survives_legacy_reader_edit` with `--ignored` and `RIZZ_TEST_LEGACY_READER` from `75152e38e`, SHA-256 `e4bb512f57519642174328cef2ab169ebb7c01de7f6a82c58d54c57d08336f2e`|1/1|`f4bf331461d4f204a8909a4d86f27e621883e39130302c3de58f31060b8d4a7b`|
|Additional collection missing/resident PCM, collected Strings/Grains replacement, save alias/replacement and Save As substitution|4/4|`48409aa007e420a6fe364c550c2a2a55385d7c27ecc453e509ea9b952160e863`|

The three new cases covered duplicate/split identity and orphan reopening, unrelated edits and Save As while recipe-only media is offline, and two successive mounted prints. The stored original clip identifier remains on the wire; recall now binds to verified printed media, WAV hash, rate and recipe digest. `optional_source` explicitly excludes media referenced by any arrangement clip. Keep interrupted publication, ordinary native first use and cross-platform checks open. No listening verdict. Combined browser completion and asynchronous save changes require fresh interaction tests after any approved intake.
