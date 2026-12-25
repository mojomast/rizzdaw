# Portable stale-owner regression pack (U60–62)

Target: Studio at `9d3b1fdd8dc778ce8125706c776000e509f748d6` (`task/astra093-welcome-recovery`),
which integrates this module as `super::manifold` in `native_part.rs`.

The three pack tests — `u60_portable_stale_preset_confirmation_never_overwrites`,
`u61_portable_explicit_reload_restores_host_truth_exactly`,
`u62_portable_apply_after_reload_commits_exactly_once` in `harness_tests.rs` —
are written against the reducer surface only, so they port into either Studio
harness (`harness_tests.rs` or `native_harness_tests.rs`) verbatim except for
fixture setup.

## Dependency map

Every dependency below was verified byte-identical in meaning between the
preview lane at `9841ef93` and the production copy at `9d3b1fdd8`.

| Surface | Kind | Notes |
|---|---|---|
| `Action::SetExact { param, value }` | action | same arm both trees; respects descriptor range — use in-range values per slot (decay 0..30ish, brightness/pickPosition 0..1) |
| `Action::SelectPreset(index)` | action | arms `pending_switch` on a dirty draft; needs ≥2 presets in the fixture |
| `Action::ConfirmSwitch` | action | refuses `NoEditor` when nothing armed — the refusal IS the assertion |
| `Action::HostReplaced { instance, revision, applied }` | action | stales only when `baseline_revision != revision` — echo replacements never stale |
| `Action::ReloadStale` | action | byte-identical arm both trees |
| `Action::Apply` | action | refuses `StaleDraft` while stale |
| `editor.stale` / `editor.pending_switch` / `editor.draft` / `editor.baseline_revision` | state fields | identical semantics both trees |
| `instance.applied` / `instance.revision` | state fields | identical semantics both trees |
| `Intent::SetParam { instance, key, value }` | intent | slot-order emission, keyed, instance-bound |
| `Refusal::StaleDraft` / `Refusal::NoEditor` | refusal variants | identical both trees |

**Fixture requirements**: one ready Strings instance open in the editor
(`InstanceId(1)` in both preview and Studio harnesses), at least two presets
for the arming path. No mounted UI, no scroll, no focus — the pack never
touches the element tree.

**Non-dependencies** (deliberately unused, so the pack stays portable):
print intents (production carries `revision`, preview does not — divergent),
support truth / `RevertDraftEdit` (preview-only, U24+), granular family
(preview-only), entry modifiers (production-only).

## What already runs in Studio at 9d3b1fdd8

| Assertion | Studio test | Status |
|---|---|---|
| armed `pending_switch` cleared on replacement; ConfirmSwitch+Apply after replacement write nothing; draft preserved; applied = host truth | `u17_every_decline_and_external_replacement_preserve_all_seven` (native_harness_tests.rs) | covered — but asserts only absence-of-effect, not the typed refusal |
| stale banner mounts; reload clears stale and unmounts banner | `stale_banner_blocks_and_recovers` (harness_tests.rs) | covered mounted — but never asserts the reloaded draft IS host truth bit-exact |
| echo replacement never stales | — | **not covered in Studio** |
| reloaded draft == host truth bit-exact; baseline_revision follows | — | **not covered in Studio** |
| editor unpoisoned after reload (mutation paths work immediately) | — | **not covered in Studio** |
| post-reload Apply emits exactly the new edits, exactly one revision increment, stale values never resurrected | — | **not covered in Studio** |

The three pack tests close exactly the uncovered rows. The first row's
stronger form (typed refusals, not just absence-of-effect) is in
`u60_portable_stale_preset_confirmation_never_overwrites` and can replace or
extend `u17`'s replacement half when ported.

## Reload-focus port source map (U66–68)

Frozen Studio at `9d3b1fdd8` carries the same focus-stranding defect this
lane fixed in U64: its `stale_banner` reload button is
`on_press(|s: &mut S| dispatch(s, Action::ReloadStale))` — the banner
unmounts on activation and keyboard focus strands on the unmounted key.

The port is minimal because production already owns every piece of
infrastructure except the handler change itself:

| Piece | Production status at 9d3b1fdd8 | Port action |
|---|---|---|
| `focus_cursor<S>(s, tx)` helper | **already exists** in `panel.rs` (line ~536) — targets `manifold-param-{key}` at the cursor | reuse as-is |
| `on_press` accepting `\|s: &mut S, tx: &mut Tx\|` | framework-level, already used by production's row handlers | no change |
| reload press handler in `stale_banner` | state-only closure — the defect | replace with the tx form, calling `dispatch` then `focus_cursor` |
| `focus_after_repair` fallback chain | absent — but **not needed**: production has no support truth (`control_supported` appears zero times), so the cursor row always exists | skip; adopt only if support truth is ever ported |

Exact port diff (production `panel.rs`, `stale_banner`):

```rust
// before
.on_press(|s: &mut S| dispatch(s, Action::ReloadStale)),
// after
.on_press(|s: &mut S, tx: &mut rune::Tx| {
    dispatch(s, Action::ReloadStale);
    focus_cursor::<S>(s, tx);
}),
```

Verification tests to port alongside (mounted, harness-neutral):
`u64_keyboard_reload_restores_host_values_and_focus` (core recovery),
`u66_replacement_arriving_while_reload_focused_still_loads_the_newest_truth`
and `u66_repeated_owner_changes_repeat_the_keyboard_recovery_exactly`
(moving-owner cycles). `u67` is preview-only — it exercises the
zero-supported fallback production does not have.
