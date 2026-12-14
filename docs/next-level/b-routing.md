# B · Buses and routing: sends, return inserts, real sidechain

Read [README](README.md), [context.md](context.md) §2 "Routing today", and
the code first:
- `crates/rizz-engine/src/mix.rs` (the routing `Patch`);
- `crates/rizz-engine/src/mix/graph.rs` (resolution, cycle check, solo);
- `crates/rizz-engine/src/mix/dsp.rs` (the `Channel`: wet return, low-pass,
  duck, lanes);
- `crates/rizz-engine/src/plan.rs` (`connect`: latency compensation, inputs,
  keys);
- `crates/rizz-engine/src/render.rs` (`process_graph`, `mix_track`);
- `crates/rizz-engine/tests/routing.rs`, `routing_time.rs` and
  `mix/dsp/tests.rs`.

## Why

Today's routing engine is careful, but it can't do much:
- **Sends:** one per track, post-fader and post-mute only.
- **Returns:**
  - Echo and Room are fixed effects with no settings;
  - their insert chain runs *before* the built-in effect, so you can't
    EQ or compress a reverb return.
- **Sidechain is only the built-in duck:**
  - attack 6 ms and release 140 ms are fixed;
  - full depth arrives when the key reaches −6 dBFS;
  - the key is read **after** its own fader and mute, so a muted
    "ghost kick" turns the duck off (asserted in
    `routing.rs::solo_keeps_the_detector_live_without_leaking_its_audio`).
- **No device takes an external key:** not the built-in Compressor or Gate,
  and CLAP/VST3 aux inputs are deliberately deactivated
  (`rizz-plugin-clap/tests/vst3.rs::sidechain_effect_processes_main_bus_with_aux_deactivated`).

"Proper routing" in this lane means:
- **up to 8 sends per track**, each pre- or post-fader;
- **plain return buses** whose inserts you choose, in any order;
- a **sidechain key on the built-in duck, Compressor and Gate, and on
  hosted plugins**, which can tap a muted or silent trigger track.

## Invariants for every B card

- **Old projects don't change.**
  - A v1 routing patch must render bit-identically: the Afterglow hash,
    the showcase and factory PCM, and every existing routing test
    *unchanged*.
  - A patch that only uses v1 features is still **written as v1**, so
    files saved by the new build open in 0.9.0.
- **RT safety (SPEC §4.1).**
  - Every new buffer (pre-fader taps, key buffers, extra send inputs) is
    allocated at plan compile, inside the existing delay and memory budget
    (`reserve_delay`).
  - Nothing grows on the audio thread.
- **One graph.** Sends, outputs, duck keys and device keys all go through
  the single cycle check in `Graph::build`. Latency compensation aligns
  every key with the signal it controls (today's duck-key rule in
  `connect`, generalised).
- **Solo semantics are preserved.** A key is a control edge: it keeps its
  source computing without making it audible (today's `needed` vs
  `through`).

## B0 — Routing v2 design and CR (Astra, CR preapproved)

Deliverables:
- `docs/next-level/routing-v2.md`;
- the CR draft;
- the v2 `Patch` types with validation and v1↔v2 conversion in
  `crates/rizz-engine/src/mix.rs`;
- **red tests** in `crates/rizz-engine/tests/routing_v2.rs` that B1–B3
  turn green.

Decide and document the following, with exact processing order:

1. **Sends.**
   - `sends: [Send { target, db (−60…+6), tap }]`, at most **8** per track.
   - Each `tap` is either:
     - `PostFader`, after the fader, pan and mute (today's send); or
     - `PreFader`, after inserts and the channel stage (lanes, duck), and
       before the fader, pan and mute.
   - A v1 `send`/`send_db` maps to `sends[0]` with `PostFader`.
   - Sending to self, to a plain track, or duplicating a target is invalid.
2. **Return buses.**
   - Add `Role::Return`, a dry bus whose own insert chain is the effect.
   - The "+ Return" UI and agent ops default to `Return` with a built-in
     `Reverb` or `Delay` device inserted, so the user can add EQ or
     compression *after* it.
   - `Echo` and `Room` stay exactly as they are, for compatibility (no
     migration, identical renders). The UI labels them "Classic echo" and
     "Classic room" and stops offering them for new returns.
3. **Duck v2.** Duck settings with v1 defaults:

   | Setting | Range | v1 default |
   |---|---|---|
   | `amount_db` | 0–24 | 9 |
   | `attack_ms` | 0.1–50 | 6 |
   | `release_ms` | 10–1000 | 140 |
   | `full_depth_dbfs` | −40…0 | −6 |
   | `key_tap` | `PostFader` \| `PreFader` | `PostFader` |

   A v1 duck must take exactly the v1 code path, so the floating-point
   arithmetic stays identical.
4. **Device keys.**
   - `device_keys: [{ device: DeviceId, source: TrackId, tap }]` in the
     same `org.rizzdaw.mix` extension. This avoids changing the frozen
     `Device` contract.
   - A key on a device whose kind can't take one is a validation error.
5. **The device-side interface** for B3/B4: how a keyable built-in
   receives a stereo key slice per block. Prefer an extension of the
   rizz-dsp device processing call with a default "no key" path. Write
   down whether this touches a frozen rizz-core trait. If it does, that's
   the CR text.
6. **Pre-fader tap cost.**
   - A track keeps one extra stereo buffer only if something reads its
     pre-fader tap.
   - Charge it to the plan budget.
   - Specify the cost at 64 tracks with 2 pre-fader consumers each.
7. **Version rule:** write `version: 1` when representable, otherwise
   `version: 2`. A v2 file opened in 0.9.0 is refused by its validator
   (it is today, because `version != 1` fails). Document that, and make
   sure the error message is clear.

Red tests (the numbers are the spec; don't derive them from code):
- `pre_fader_send_ignores_fader`: source at 0.5 DC, fader −60 dB, a
  PreFader send at −12 dB → the return receives `0.5 × 10^(−12/20)`
  within 1e-6.
- `post_fader_send_matches_v1_bit_exact`: the v1 send fixture renders
  identically through `sends[0]`.
- `eight_sends_sum_with_their_gains`: 8 returns, gains −1…−8 dB, each
  receives exactly its copy.
- `ghost_key_ducks_while_muted`: a muted key track with `key_tap:
  PreFader` ducks the target by the configured 12 dB within 1e-4 at
  steady state, and contributes **exactly 0.0** to the master.
- `duck_v1_defaults_are_bit_identical`: the existing
  `mix/dsp/tests.rs` duck fixtures, rendered through a v2 patch with
  default settings, match bit for bit.
- `device_key_edges_join_the_cycle_check`: A keys a device on B while B
  sends to A → "Routing cycle".
- `return_insert_runs_after_its_effect`: a Return with
  [Reverb, Gain −6 dB] equals the Reverb output × 0.5012 within 1e-6.
- `v1_patch_round_trips_as_v1`: read a v1 JSON, apply it unchanged, and
  get the same JSON bytes.

## B1 — Engine: multiple sends, taps and the Return role (Astra)

Depends on B0. Turn B0's send, tap and Return red tests green in
`mix/graph.rs`, `plan.rs` (`connect`) and `render.rs` (`process_graph`,
`mix_track`).

- **Pre-fader tap:**
  - copy `l/r` into the track's tap buffer just before `mix_track`
    applies the fader, pan and mute;
  - a reader with `PreFader` reads that buffer, and latency compensation
    treats it like the departure point (same latency as post-fader, since
    the fader adds none).
- **Input order:**
  - inputs to a bus are summed in route order, then send index;
  - a v1 project keeps its existing sum order, so the bit-exact tests
    hold.
- **Solo:** extend the reverse pass so a PreFader reader marks its source
  `needed` without opening it to the master.
- **Plan swap** carries tap buffers and the new delay lines the same way
  as existing `Input` delays.
- **Tests:**
  - all B0 send and return red tests;
  - every existing routing, timing and DSP test, unchanged;
  - block-size invariance (1, 64, 97 and 512 frames) on a project with
    8 sends, 2 PreFader taps and a 64-sample-latency insert on a Return;
  - impulse alignment at the master, ±0 samples;
  - the allocation guard around `process_block` for that project.

## B2 — Duck v2, ghost key and compatibility suite (Flash, Astra review)

Depends on B1.
- Implement the duck settings in `mix/dsp.rs`:
  - coefficients come from `attack_ms`/`release_ms` at compile;
  - the detector scales with `full_depth_dbfs`;
  - the key tap is resolved through B1's tap buffers.
- Keep the v1 arithmetic path bit-identical. It's simplest to keep the
  current `Duck::new` for v1 defaults, and test that the v2 settings at
  v1 values match it bit for bit.
- Add `crates/rizz-engine/tests/routing_compat.rs`. Open every example
  project (`examples/**/*.rizz.json`), compile it, render 4 bars, and
  compare against renders from the base commit's binary (generate the
  references in the test setup with the frozen v1 path), with identical
  bytes. Keep the fixtures small: no new committed audio.
- Turn green: `ghost_key_ducks_while_muted`,
  `duck_v1_defaults_are_bit_identical`.

## B3 — External key for built-in Compressor and Gate (Astra, CR preapproved)

Depends on B1 and X0. X0 owns the `BuiltinKind` batch and device
template; build on the accepted template.

- Implement B0's device-key interface:
  - the plan resolves `device_keys` to a key `Input` on the owning
    track, aligned by latency compensation;
  - the render loop hands the key slice to that device inside
    `run_chain`.
- **Compressor:** a `key` toggle (internal | external); the detector
  reads the key, and gain applies to the main input. Add a key high-pass
  at 20–500 Hz (default off) so a kick key can ignore sub rumble.
- **Gate:** the same, so a hat can gate a pad.
- **Shared types:** put the key-capable trait and buffer types in
  `crates/rizz-dsp/src/key.rs` so the X-lane devices (Squash, Transient,
  Pump in "trigger" mode) can opt in later with no engine change.
- **Parameters:** register the new parameters in the single parameter
  registry (README rule 3), including help text.
- **Tests:**
  - with the key silent, output equals input bit for bit (below the
    threshold);
  - with the key at −6 dBFS, threshold −20 dB and ratio 4:1, steady-state
    gain reduction is 10.5 dB ± 0.5 dB (from the R-DSP-03 static curve);
  - none of the key audio reaches the output (correlation with the key
    under 0.01 on noise input);
  - a key from a soloed-off track still works and stays inaudible;
  - block-size invariance;
  - the allocation guard.

## B4 — Plugin sidechain inputs (Astra, Windows verification)

Depends on B3. NL2.
- **Activate the first auxiliary stereo input** when a device has a
  `device_keys` entry:
  - CLAP: the non-main input port listed by `audio-ports`;
  - VST3: `IComponent::activateBus(kAudio, kInput, 1, true)`, which
    `vst3/component.rs` already calls for deactivation.
- Feed it B3's aligned key slice. Without a key, keep today's
  deactivate/neutral policy (`crates/rizz-plugin/src/layout.rs`), so
  existing projects host plugins exactly as before.
- **Fixture:** extend the `SIDECHAIN` test fixture (inputs `[2, 2]`) so
  it writes `main × gain + key × k` and prove:
  - the key arrives sample-aligned;
  - it's silent when unkeyed;
  - activation happens on the main thread, never in `process`.
- **Edge cases:** reactivation on plan swap; a plugin that refuses the
  bus (fall back to unkeyed, with a visible warning); a mono aux (feed
  the left key channel); more than one aux (only the first gets the key).
- **Windows checks:** a real sidechain-capable plugin keyed from a kick,
  in both CLAP and VST3, recorded in the handoff.

## B5 — Agent `route` v2 (Flash)

Depends on B2 and B3.
- Move the route op into `apps/rizzdaw-cli/src/agent/edit/route.rs`. The
  integrator wires the dispatch table.
- Accept the v1 fields (`output`, `send`, `send_db`, `duck_from`,
  `duck_db`) unchanged, plus:
  ```json
  {"op":"route","track":"Bass",
   "sends":[{"to":"Verb","db":-14,"tap":"post"},{"to":"Crush bus","db":-6,"tap":"pre"}],
   "duck":{"from":"Ghost kick","db":10,"attack_ms":2,"release_ms":180,"tap":"pre"},
   "key":[{"device":"Glue","from":"Kick","tap":"pre"}]}
  ```
- Add `{"op":"add_return","name":"Verb","effect":"reverb"|"delay"|"none"}`,
  creating a `Return` with the device inserted.
- Update the catalog entries (the integrator wires `catalog.rs`) and
  `docs/agent-guide.md` (coordinate with A9).
- **Tests:**
  - the v1 acceptance JSON in `apps/rizzdaw/src/acceptance_tests.rs`
    still passes;
  - every v2 field round-trips;
  - invalid targets give the graph's exact error text.

## B6 — Mixer and canvas UI for sends and keys (Flash)

Depends on B2, B3 and U0. Follow the view-model pattern:
`crates/rizz-ui/src/vm/mixer.rs` has the logic, and views only draw.

- **Strips:**
  - a send section with up to 8 slots per strip; show 2, then "+N"
    expands;
  - each slot has a target picker, a level knob (drag records one undo
    step, as in today's `mixer_return_round_trip` test) and a pre/post
    toggle labelled "Pre" with a tooltip.
- **Duck panel** on the strip or inspector: source picker, amount,
  attack, release, and a "Use muted trigger" toggle (= `PreFader` key
  tap).
- **Device cards:** a "Key" header picker on keyable devices (Compressor,
  Gate and opted-in X devices) listing tracks, with a small key-level
  meter.
- **Canvas** (`apps/rizzdaw/src/canvas/graph.rs`): draw key edges dashed
  and send edges with a pre/post marker. The inspector explains each
  edge in one sentence.
- **"+ Return"** offers "Reverb return", "Delay return", "Empty return"
  and "Group".
- **Tests:** kittest flows to add a pre-fader send, set a ghost-kick duck,
  and key a compressor, each one undoable in one step, with UI checklist
  items in [verification.md](verification.md).

## B7 — Routing recipes (Flash)

Depends on B5 and B6. One-click and one-op setups, built only from B5
ops:
- `drum_bus` (group + glue Compressor);
- `parallel_crush` (PreFader send to a Return with Saturation and Squash
  once X1 lands);
- `reverb_return` (Return with Reverb, then Equalizer high-pass at
  250 Hz);
- `ghost_kick_pump` (a muted 4-on-the-floor or half-time kick track keying
  the duck on every bass and pad track);
- `kick_bass_duck`.

Deliverables:
- `crates/rizz-engine/src/mix/recipes.rs`, data only;
- the CLI op `{"op":"routing_recipe","name":…,"tracks":[…]}`;
- the menu in the "+ Return" button;
- `docs/routing.md`, a user guide with a diagram per recipe.

Tests: each recipe renders, validates and passes `listen` (A2: duck depth
≥ 3 dB where relevant).

## B8 — J7 routing journey tests (Flash, Astra review)

Depends on B2, B3 and B5. Automate [acceptance.md](acceptance.md) J7 in:
- `crates/rizz-engine/tests/j7_routing.rs` (engine numbers);
- `apps/rizzdaw-cli/tests/j7_routing.rs` (the agent path, ops only, from
  an empty project).

These tests are the definition of done for the lane. Write them from the
numbers in J7, not from the implementation.
