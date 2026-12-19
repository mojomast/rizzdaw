# RE-NL-05 · sequencer/dynamics compatibility with NL1 routing and print

Verdict: **uncovered signal paths found; approval withheld**.

Inputs reviewed:

- L `405340f3e6e8101263a3b70c8591ad6bb5bd4bd8` / tree `ea5b41395810f9219a5969c038b021cc5ca66a44`
- N `e0045cf365cb2fd4ed608a96919b8f95aba7fe9c` / tree `0157edce0765aa90cd57a6071b704096b13a0b22`
- N head subject: `Review desktop dynamics telemetry over the sequencer and intent checkpoint`

This is a static plus focused-runtime Linux review. It does not approve Windows/UI interactive behavior, publication, merge, or any production change.

## Baseline compatibility evidence

The NL1 routing implementation and routing regression corpus are byte-stable between L and N. `git diff --name-only L N` over `crates/rizz-engine/src/mix`, `crates/rizz-engine/src/render.rs`, and the routing tests `j7_routing`, `routing`, `routing_compat`, `routing_keys`, `routing_sends`, and `routing_time` produced zero paths. The N `plan.rs` delta is limited to resolving per-track/per-route MIDI-FX, passing it into Forge score/synth compilation, charging plan cost, and preventing dry fallback for active transformed chains.

Focused checks run at exact N in `/tmp/rizzdaw-n-rollback`:

```sh
cargo test --locked -p rizz-engine --test forge_print --test forge_score --test modulation_inserts --test j7_routing --test routing_time --test routing_compat --test routing_keys --test routing_sends --no-fail-fast
# 70 passed, 0 failed, 2 ignored

cargo test --locked -p rizzdaw --lib midi::steps -- --test-threads=1
# 6 passed, 0 failed

cargo test --locked -p rizzdaw --lib audio::bass::dynamics::tests -- --test-threads=1
# 4 passed, 0 failed

cargo test --locked -p rizz-dsp --lib x10 -- --test-threads=1
# 4 passed, 0 failed

cargo test --locked -p rizz-engine --test key_meter --test routing --test transport --no-fail-fast
# 22 passed, 0 failed

cargo test --locked -p rizzdaw-cli --test intents --test routing_recipe --test j7_routing --no-fail-fast
# 6 passed, 0 failed, 1 ignored
```

Relevant pinned references in the passing corpus:

- K6 sequencer: `midi::steps::tests::exact_wire_notes_at_each_size_and_one_undo`, `probability_is_baked_and_accent_saturates`, `off_grid_long_polyphonic_and_foreign_pitches_survive`, `locked_strum_invalidates_pending_steps_and_survives_baked_edits`, `identical_project_replacement_drops_unapplied_steps`, and `comparing_octaves_leaves_steps_valid_until_apply`.
- Print/score: `print_matches_shared_voice_render_and_reopens`, `verified_save_opaque_resave_and_live_tail`, `deterministic_bytes_stale_automation_and_independent_damage`, `seeded_velocity_reprint_tracks_seed_and_order_but_not_project_key`, `forge_print_keys_midi_fx_and_project_scale_but_keeps_original_score`, `local_motion_keys_owner_and_structural_edits_even_at_zero_depth`, `ordered_key_and_source_validation`, `trimmed_midi_fx_expansions_share_the_instrument_plan_budget`, `a_pattern_on_a_print_never_replaces_the_backing_audio`, and `engine_renders_the_live_instrument_or_the_print_exactly_once`.
- NL1 routing/key paths: `squash_external_key_reaches_the_low_detector_without_mixing_the_trigger`, `muted_and_solo_excluded_pre_keys_drive_real_devices_without_bleed`, `align_both_directions_before_automation_and_keep_pending_audio_on_swap`, `key_meter_waits_for_alignment_and_does_not_bleed`, `solo_keeps_the_detector_live_without_leaking_its_audio`, `parallel_paths_align_before_group_devices_and_again_at_master`, `wet_history_survives_plan_swap_and_resets_on_seek_and_stop`, plus the CLI `routing_recipe` and `j7_routing` tests.
- T-275 observer composition: `x10_factory_audio_and_external_key_match_native_processors`, `x10_track_master_selection_and_independent_squash_notifications`, `x10_stop_disable_expiry_removal_and_identity_require_new_audio`, `x10_carry_and_incompatible_prepared_replacement`, plus DSP meter tests for multiband and Squash.

The ignored rows were the release-only modulation performance probe, the frozen v1 CLI fixture, and the release-CLI intent reprint/rebind test. They were not counted as passes.

## Finding 1 — Rizz Rack dynamics stages are invisible to T-275 strip telemetry

`music_rack::expand` creates compiler-only layer tracks and synthesizes device IDs with `virtual_id`; the original document is not mutated. A rack stage can be any admitted built-in processor, including Squash, Compressor, Gate, Limiter, DeEsser and Multiband. Those virtual devices can therefore affect the audible owner-track signal.

T-275 polling in `apps/rizzdaw/src/audio/bass/dynamics.rs` visits only `doc.tracks()` devices and `doc.master().devices()`. Because rack-layer devices exist only in the temporary expanded plan, their IDs are absent from the document. Their readings are never enabled for the owner strip and are discarded as inactive. No test in the focused or inspected corpus combines a rack-layer dynamics stage with `poll_dynamics` or mixer reduction folding.

Consequence: a Rizz Rack layer can audibly compress/gate/limit/de-ess material while the owner strip reports no corresponding gain reduction. This is an uncovered NL1 routing path for the X10 requirement of real gain-change telemetry for every dynamics device. It does not imply audio corruption; the defect is missing/invalid telemetry.

Suggested acceptance direction: either expose/aggregate rack-layer dynamics readings onto the owning track strip with stable layer provenance, or explicitly exempt rack-internal stages in the T-275 contract. Either disposition needs a test with a rack layer containing a real dynamics stage and a second ordinary-track control.

## Finding 2 — Forge conversion admits an active Rizz Rack synth track, after which the rack becomes inert

Forge conversion gating in `apps/rizzdaw-cli/src/forge.rs` rejects an existing native instrument or `org.rizzdaw.forge` field, unresolved `org.rizzdaw.forge-*` inputs, CLAP devices, unsupported automation, and unresolved modulation. It does not reject `org.rizzdaw.music-rack`.

An active instrument rack expands only clips that `SynthBudget::parse` recognizes as live native synth patterns. The synth parser explicitly returns no source for clips carrying `org.rizzdaw.forge-score`. Forge conversion replaces the editable synth clips with one backing wrapper carrying that score while preserving the track passthrough, including the rack metadata. On the next compile the rack finds no expandable synth sources and silently contributes no layers or rack stages. The pre-conversion audible rack processing is therefore not represented in the print and does not remain live after conversion.

This contrasts with `apps/rizzdaw/src/media/bounce.rs`, which explicitly refuses an active Rizz Rack before printing and tells the user to bypass the rack or use WAV export. No inspected or executed test covers Forge conversion of an active rack track.

Consequence: a step-sequenced or ordinary native pattern in a Rizz Rack track can be converted to Forge with a successful verified print while losing the rack's layer splitting, transpose/key/velocity zones and chain processing. This is a print/NL1 routing compatibility gap, not a sequencer note-serialization failure.

Suggested acceptance direction: reject active non-bypassed Rizz Rack tracks at Forge conversion with the same clarity as bounce, or define and test an exact expanded-rack print. The negative/positive fixture should include a rack with key/velocity filtering and at least one audible chain stage.

## Paths judged compatible within this scope

- K6 writes ordinary v1 pattern notes in one checkpointed edit. Probability is baked into note presence and accent into velocity before persistence; there is no hidden runtime randomness for print invalidation. Non-editable off-grid, long, polyphonic and foreign-pitch notes are preserved rather than silently quantized away.
- K5 transforms complete patterns before tick/frame conversion and print rendering. Print keys include active chain content and key only when needed; the passing seeded-velocity and project-scale tests cover the important invalidation boundaries.
- Forge print intentionally renders instrument audio before clip gain, fades, routing and FX. Consequently downstream NL1 routing is not part of the print hash and remains live after print; this is architecturally consistent, not a missing key input.
- T-275 observer wrappers delegate audio and external-key processing to native processors before publishing meter state. The passing external-key equality and NL1 routing tests compose to cover ordinary document devices in routed paths.
- Print backing remains on the same document track, so ordinary document insert dynamics retain stable device IDs and telemetry across conversion/reprint in the covered non-rack path.

## Non-blocking coverage boundaries

- There is no single end-to-end test that drives the K6 egui control through Forge conversion. The approval-relevant parts are nevertheless covered transitively by exact v1 wire serialization tests at the UI boundary and by engine print tests consuming that same v1 schema.
- There is no single desktop-factory observer test embedded in a fully routed external-key NL1 graph. The exact audio/key equality tests plus unchanged routed-engine regression corpus compose the same boundary, but they are not one integration fixture.
- `apps/rizzdaw-cli/tests/intents.rs::published_copies_rebind_as_no_ops_without_creating_more_files` remains ignored because it is a release-CLI real-print/reload/rebind matrix. It is outside this sequencer/dynamics review and was not used as evidence.

## Required recipient action

Linux should disposition the two rack findings before RE-NL-05 can become an approval. If either finding is intentionally out of scope for NL1/T-275, that scope exclusion needs to be explicit and test-pinned; otherwise the correction needs a regression covering the named signal path.
