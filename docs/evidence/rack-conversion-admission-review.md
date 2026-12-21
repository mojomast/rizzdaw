# RE-RACK-12 — Forge conversion admission boundary review

> **CORRECTION (2026-12-19, QA-RACK-16):** the "approved" verdict below is partially superseded. Windows QA confirmed by native execution (`forge_host` 2 passed / 1 failed at exact K) — and RE confirmed statically afterward — that the bypassed-rack conversion path never executes: `conversion_track` admits a bypassed rack, but `bind` → `BoundSource::with_automation` → `RackInputs::read` (`crates/rizz-engine/src/forge_node/lanes/rack.rs:94–100`) returns `Err("Expected an explicit Forge rack mapping")` for *any* unmapped `MusicRack` regardless of `bypass`. The statement in §4 that the K regression test "proves … bypassed-rack conversion success" is therefore wrong: that test itself fails natively, and this review did not execute it. The admission-boundary findings (guard placement in the single shared helper, fail-closed malformed handling, no alternate entry bypass, historical reopen, reprint) are unaffected and stand. The bypassed-rack behavioral approval is **revoked**; Linux owns the respin per QA-RACK-16's fix direction, and RE re-review of the successor must trace the post-admission binding path, not just admission.

Queue item: RE-RACK-12 (`N+K`, static scope independent of Windows, recipient Linux).

Inputs:

- `N = e0045cf365cb2fd4ed608a96919b8f95aba7fe9c` / tree `0157edce0765aa90cd57a6071b704096b13a0b22`
- `K = ddf803fa6724d669e1c4bb686829b49752ced847` / tree `db5fb014f1dab03c1a366761c7b7088a938425fd` — "Refuse new Forge conversions that would drop an active music rack" (two-file delta on N: `apps/rizzdaw-cli/src/forge.rs` +11, `apps/rizzdaw-cli/tests/forge_host.rs` +103)

Verdict: **approved in static scope** — the guard closes the RE-NL-05 finding-2 admission hole, no alternate entry bypasses the shared check, and malformed racks fail closed. Two non-blocking observations recorded below for Linux disposition. Review is static; the K regression test was read but not executed on this host.

## 1. Conversion admission boundaries — covered

The guard lives in `ProjectForge::conversion_track` (`apps/rizzdaw-cli/src/forge.rs`), the single shared admission helper for every new conversion: `plan_conversion`, `stage_conversion` and therefore `convert` all call it. Every conversion entry at K routes through one of those:

- GUI draft conversion: `apps/rizzdaw/src/media/forge.rs` (`start_forge` → `stage_conversion`); errors propagate as `Err(String)` to the user — the `.unwrap()` call sites in `audio/forge.rs`, `audio.rs` and `media/freeze/forge.rs` are all inside `#[cfg(test)]` modules, no production panic path.
- CLI batch/agent conversion: `apps/rizzdaw-cli/src/agent/batch/forge.rs` uses `plan_conversion`/`convert` — same helper.
- Song-template conversion: `new_song.rs` uses `convert` on rack-free factory templates.

The guard refuses when the rack key is present and `MusicRack::read` yields a non-bypassed rack, with user-visible copy: "Bypass Rizz Rack before converting to Forge. Use WAV export to include the rack." This mirrors the bounce/print refusal (`media/bounce.rs`), giving consistent product behavior.

## 2. Historical reopen — not regressed

`conversion_track` is only reachable from new-conversion admission. Load, trusted-open verification (`project/trusted.rs`), save-time verification (`project/forge.rs`) and freeze/thaw paths never call it. Projects printed before the guard existed — including any with racked Forge lanes — still open, verify and render unchanged. The guard comment ("Check only new conversions: historical prints still need to open") matches the code.

## 3. Reprint — correct by construction

Reprint (`forge/reprint.rs`) never re-admits conversion: `RecipeScore::read` requires an already-converted lane (exactly one backing wrapper, enabled saved slot) and `edited()` refuses any change to the saved Forge identity or backing clip. Track passthrough other than the slot field is preserved verbatim, so a bypassed rack surviving conversion also survives reprint. Reprint renders instrument audio pre-rack; rack state is neither consumed nor mutated.

## 4. Malformed rack handling — fails closed at admission

`MusicRack::read` parses **and** validates (`rack.validate()`), with a 128 KiB wire cap and `deny_unknown_fields`. At conversion admission:

- unparseable or semantically invalid rack JSON → `InvalidData` error, conversion refused (fail closed);
- `null` or wrong-typed rack value → same refusal;
- unicode-escaped key smuggling is not a bypass because both the presence check and the read go through the same `serde_json` parse (keys normalize identically).

The K regression test covers active-rack refusal on both `plan_conversion` and `convert`, malformed-rack refusal, byte-identical source preservation (no `forge-*` staging residue), bypassed-rack conversion success, and passthrough preservation of the rack plus unrelated vendor keys. **(Superseded per the correction above: the bypassed-success assertion does not hold — the test fails natively at exact K because `RackInputs::read` rejects unmapped racks regardless of bypass before any print. The refusal paths for active/malformed racks do fire in the guard itself, but the active-case test assertion `contains("rack")` is a weak discriminator that cannot distinguish the guard from the downstream `RackInputs` error, as QA-RACK-16 also found.)**

## 5. Alternate entry review — no bypass found

Rack-write paths at K, exhaustively:

- `Session::commit_rack` (only GUI project mutation path) — guarded by `editable_rack` (refuses any track with a native instrument, `org.rizzdaw.forge` or Forge `RACK_KEY`), plus `validate()` and `check_track()`.
- `agent/edit/forge_rack.rs` — the deliberate Forge macro-control rack surface. It can only edit macro `values` and `mappings`; it cannot add chains/stages, cannot flip `bypass`, and `RackInputs::read` re-verifies the result.
- `app/library/racks.rs` — audition-only temporary document, never mutates projects.
- `session/rack/lanes.rs` writer — test module only.
- `session.rs` reset — removes stale extension copies, opposite direction.

Post-conversion activation of a preserved bypassed rack is not reachable through any admission path: the GUI refuses all rack edits on Forge lanes, and the agent editor cannot touch `bypass`. Defense in depth additionally exists at compile time (`music_rack.rs` expansion skips racks failing `check_track`, and Forge backing wrappers are not synth sources per the `SynthBudget::parse` `forge_score` guard), so even a hand-crafted project cannot expand a rack over Forge backing audio.

## Observations for Linux disposition (non-blocking)

1. **Bypass-then-convert strands the rack.** The guard's advice ("Bypass Rizz Rack before converting") is irreversible in practice: after conversion the rack metadata is preserved but `editable_rack` refuses all rack edits on Forge lanes, so the bypassed rack can never be re-enabled or edited through the GUI. This is the correct conservative direction, but the user-visible copy does not say the bypass is permanent. Linux may want clearer copy or an explicit product decision.
2. **Compile-time silence for unreadable/ineligible racks.** Expansion treats malformed racks as opaque (`continue`) and skips racks failing `check_track` without any render warning; the GUI rack panel surfaces the error ("… Original rack retained") but headless/CLI renders produce dry audio silently. Pre-existing behavior, outside the conversion guard, flagged per the review scope.
3. **Test execution.** The K regression test was reviewed statically but not executed here (cold Rust toolchain build exceeds this review's scope); `cargo test -p rizzdaw-cli --test forge_host conversion_preserves_rack_or_refuses_before_printing` is the focused command for a host with a warm target dir.

Checks run: static source review at exact K (diff N→K read in full; all `MusicRack::KEY` writers, all `ProjectForge`/`plan_conversion`/`convert` call sites, and the compile-time expansion path inspected). Not verified: runtime behavior, Windows-native behavior, anything outside the two-file delta and its direct call graph.
