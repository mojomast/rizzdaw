# Context for builders

The orchestrator inlines the sections a card needs into Flash prompts. Astra
builders read the whole file. Paths are relative to the repository root, at
`main` `745e4ab` (v0.9.0).

## 1. Invariants (binding, summarised; the sources win)

- **Originality** (SPEC §0.2): no other DAW's binaries, decompiled material,
  extracted assets, strings or proprietary formats. Public technique
  articles and papers are fine for concepts. Never copy presets,
  wavetables, sample content, parameter maps or product names from
  commercial instruments.
- **Real-time safety** (SPEC §4.1): no panics, allocation, locks, I/O or
  syscalls on the audio thread. That covers anything reachable from
  `Engine::process_block`. `crates/rizz-engine/src/alloc_guard.rs` and
  `crates/rizz-engine/tests/rt_safety.rs` enforce it. New RT code must run
  under the allocation guard in tests.
- **Determinism:** offline renders are bit-identical across block sizes and
  repeated runs on one machine. Range renders start from the true project
  origin (`rizzdaw-cli review`). Inspire and every existing project must
  render exactly as before.
- **Root files are integrator-owned:** workspace `Cargo.toml`,
  `Cargo.lock`, `rust-toolchain.toml`, `deny.toml`, `scripts/`, and
  `rizz-core` public contracts. Use a CR draft (`docs/changes/README.md`).
- **Unknown data survives:** CR-002 passthrough must round-trip
  unrecognised fields and extensions.
- **Saves are verified:** `rizz-persist` writes to a temporary file,
  verifies it and renames. Never bypass it.

## 2. What exists (with paths)

### Instruments

- **Inspire**, the native synth:
  - patch model: `crates/rizz-engine/src/inspire.rs`;
  - voice: `crates/rizz-engine/src/inspire/voice.rs`;
  - banks: `crates/rizz-engine/src/inspire/banks.rs`.
  
  It's stateless (output is a pure function of note age). Wavetables have
  1,024 samples and 7 mip bands built once with `OnceLock`. The "filter" is
  a spectral interpolation between mip bands. There's one sine LFO in tenths
  of a Hz, not synced. The matrix has four routes; the sources are
  Lfo/Envelope/Velocity/Key and the targets Cutoff/Blend/Phase/Level/Ring.
  The arpeggiator is synced to the project tempo. There are 104 factory
  presets in 8 banks plus 3 Classic additive tones. Docs:
  [inspire-synth.md](../inspire-synth.md).
- **Clip scheduling:** native MIDI clips store
  `org.rizzdaw.pattern` v1 in clip passthrough.
  - `crates/rizz-engine/src/synth.rs` partitions notes into at most 32
    monophonic lanes per clip (256 per plan), up to 4,096 notes.
  - `crates/rizz-engine/src/instrument.rs` compiles the same patterns into
    sorted edges plus chase lanes for **hosted** instruments (CLAP/VST3)
    through `rizz_plugin_clap::InstrumentEvents`. That's the path a native
    stateful instrument should share.
- **Sampler:** `apps/rizzdaw/src/sampler.rs` and `apps/rizzdaw/src/sampler/`
  ([inspire-sampler.md](../inspire-sampler.md)).
- **Drums:** v2 racks with 4–16 pads and up to 64 steps, probability,
  ratchets and microtiming. Code: `apps/rizzdaw/src/studio/drums*` and
  `apps/rizzdaw-cli/src/rack.rs`. CLI presets: `pulse`, `breaks`, `house`,
  `empty`.
- **Hosted plugins:** CLAP (`crates/rizz-plugin-clap`) and VST3
  ([vst3.md](../vst3.md)), with session trust grants and CR-006 bus policy.

### Effects

- **16 built-ins** in `rizz_core::BuiltinKind` (`crates/rizz-core/src/document.rs`,
  `BuiltinKind::ALL`): GainPan, Filter, Compressor, Equalizer, Reverb,
  Delay, Chorus, Flanger, Phaser, Saturation, Distortion, Multiband, Gate,
  De-Esser, Limiter and Imager.
- **DSP:** one module each in `crates/rizz-dsp/src/`. `lib.rs` maps kind →
  `params()` and kind → `create()`. Parameters are descriptor tables
  (`ParamDescriptor` with key, range, taper, default).
- **Factory chains:** 30, in `crates/rizz-dsp/src/chains.rs`.
- **Gain-reduction telemetry** exists only for the compressor
  (`Compressor::gain_reduction_meter`, an `Arc<AtomicF32>`).

### Modulation and automation

- **Effect automation**, the `org.rizzdaw.effect-lanes` v1 track extension:
  `crates/rizz-engine/src/automation.rs` (up to 64 lanes), with the
  [flow-automation.md](../flow-automation.md) editor and write modes. It's
  evaluated at sample resolution. **Instrument parameters aren't covered.**
- **Mix-map lanes:** volume, pan and filter cutoff per track
  ([mix-map.md](../mix-map.md)).
- **Rizz Rack** (`org.rizzdaw.music-rack` v1): four parallel chains,
  eight static macros, and auto-pan as the only synced movement. Code:
  `crates/rizz-engine/src/rack*`, `crates/rizz-engine/src/music_rack.rs` and
  `apps/rizzdaw/src/session/rack/`.

### Time

- **4/4 only:** `rizz_core::time` fixes `BEATS_PER_BAR` at 4, PPQ 960,
  3,840 ticks per bar.
- **Constant tempo only:** `ConstantTempoMap`. The variable map is
  R-P2-03 and was never built.

### Agents

- **CLI recipes** (`apps/rizzdaw-cli/src/agent/`, catalog in `catalog.rs`,
  edits in `edit.rs`, `edit/`, `rack.rs`) have 18 ops: mix, bus, route,
  automate, tempo, master, loop, clip, trim, crossfade, uncrossfade, insert,
  device, compose, notes, audio, rack and tone. The `compose` styles are
  chords, arp and bass, in major or minor scales
  (`apps/rizzdaw-cli/src/studio.rs`, generator
  `crates/rizz-engine/src/compose.rs`).
- **CLI commands:** render, validate, info, scan-plugins, beat, chains,
  analyze, review, align, plan, apply, and others (`apps/rizzdaw-cli/src/main.rs`).
- **Analysis:** `crates/rizz-engine/src/analysis*` covers peak, RMS, gated
  loudness and correlation. `rizzdaw-cli review` renders a range from
  the project origin.
- **MCP:** `scripts/rizz-mcp.py`, which is integrator-owned. Its tools are
  rizz_actions, rizz_align, rizz_analyze, rizz_apply, rizz_beat,
  rizz_inspect, rizz_live_status, rizz_new_song, rizz_plan, rizz_songs,
  rizz_transport and rizz_wavs. Docs: [mcp.md](../mcp.md),
  [agent-guide.md](../agent-guide.md).
- **Agent Link v1:** status and transport only. Proposal verbs need
  authenticated v2 pairing, which is still a draft.

### Routing today

These details come from reading the v0.9.0 code: `crates/rizz-engine/src/mix.rs`,
`mix/graph.rs`, `mix/dsp.rs`, `plan.rs::connect` and
`render.rs::process_graph`.

- **Per-track `Patch`** (extension `org.rizzdaw.mix`, version 1):
  - `role`: Track, Group, Echo or Room;
  - `output`: a Group, or the final mix;
  - one `send` with `send_db` (−60…0);
  - one `duck_from` with `duck_db` (0…24);
  - `volume`/`pan`/`cutoff` lanes, at most 1,024 points each.
- **Per-track processing order:**
  1. clips;
  2. sum bus inputs;
  3. **insert chain** (`run_chain`);
  4. `Channel`: the Echo/Room wet effect, the low-pass lane, the duck,
     and the volume/pan lanes;
  5. `mix_track`: fader, pan and mute (`audible`), in place;
  6. sends and keys read the result.

  So sends and keys are **post-fader and post-mute**. Echo/Room inserts
  run **before** the built-in effect.
- **Duck:**
  - linked peak detector, 6 ms attack and 140 ms release;
  - a key at −6 dBFS gives full depth;
  - a muted key gives no duck (a test asserts this).
- **The graph:**
  - Kahn topological sort with document-order ties, so a flat project
    sums in its exact order;
  - one cycle check covers outputs, sends and duck keys;
  - dangling IDs warn and fall back to the final mix;
  - solo uses `through` (audible path) and `needed` (control-only
    upstream).
- **Latency compensation:** `connect` aligns every input at its
  destination, and delays a ducked track's signal to meet its key.
- **Built-in Compressor** (`rizz-dsp/src/compressor.rs`): self-keyed
  only. Hosted plugins load with aux inputs deactivated
  (`rizz-plugin/src/layout.rs`, VST3 `activateBus` in
  `rizz-plugin-clap/src/vst3/component.rs`).
- **UI:**
  - the mixer is a dock tab with a "Full mixer" toggle
    (`rizz-ui/src/app_shell/docks.rs::mixer_panel`);
  - the routing canvas is in `apps/rizzdaw/src/canvas/`;
  - the egui adapter for routing edits is `apps/rizzdaw/src/app/mixer.rs`.
- **Windows:** eframe/egui 0.38 and wgpu 30. No child viewports are used
  yet. Plugin editors open their own host-created windows
  (`rizz-plugin-clap/src/editor.rs`).

### UI

- **The shipping app is egui:**
  - `crates/rizz-ui` holds the design system, widgets and views
    (`views/arrange`, `views/devices`, `views/mixer`, `views/visualizer`),
    with `model/controller.rs` (`DocumentController`) for edits and undo;
  - the app composition root is `apps/rizzdaw/src/app*`;
  - Studio is `apps/rizzdaw/src/studio*`, and the piano roll is
    `apps/rizzdaw/src/midi/roll*`.
- **Rune** is an experimental second frontend on `preview/rune`, in its own
  `experimental/rune` workspace. The Windows agent is testing it. New
  features in this plan target the egui app through framework-free
  view-models, so Rune can adopt them later (U0).

### Content

- **Factory content** (`examples/factory/`): 10 studies, 200 samples, 20
  kits, 50 MIDI files and 303 catalog entries, generated by `generate.py`,
  `sound.py` and `score.py`. Showcase songs are in `examples/showcase/`.
- **Asset limits:** [assets-policy.md](../assets-policy.md) and
  `tools/large-assets.txt`.

## 3. Gaps this plan closes

| Gap | Closed by |
|---|---|
| No resonant swept filter, wavetable morphing, FM, glide or mono legato in any native instrument | V lane (Forge) |
| No tempo-synced LFO and no per-beat LFO rate changes | V4, M1, M7 |
| Instrument parameters can't be automated or modulated; rack macros are static | M0–M5 |
| No up/down multiband ("Squash"), waveshaper, crusher, auto-filter, volume shaper or freq shifter | X lane |
| No genre knowledge: kits, presets, arrangements or mix targets | G lane |
| `automate` reaches 3 lanes with hand-placed points only | M5, A5 |
| Agents can't tell whether something wobbles, pumps or hits | A1–A3 |
| 4/4 and constant tempo only | T1 |
| No scale lock, chord tool, MIDI effects or slide notes | K lane |
| Beginner path: no style gallery, scattered browsers, no help on controls | U lane |
| Open audit items (WASAPI tests, bench gate, patch register, portable math, 256-frame path) | Q lane |
| One post-fader send, fixed returns, a duck that dies when its key is muted, no device or plugin sidechain | B lane |
| Mixer can't leave the main window; no two-screen layouts | W lane |

## 4. Wiring checklists

### 4.1 Adding a built-in effect

This is what CR-003 did for 13 processors. Repeat for each new kind:

1. **Integrator:** add a `BuiltinKind` variant and extend `BuiltinKind::ALL`
   in `crates/rizz-core/src/document.rs`, under the X0 CR. Exhaustive
   matches across the workspace will fail to compile until each step below
   is done. That's the point.
2. **DSP:** new module `crates/rizz-dsp/src/<name>.rs` with `params()`
   (descriptor table), `create()` and a processor implementing the same
   trait as `saturation.rs`. Register it in `crates/rizz-dsp/src/lib.rs`:
   the `params()` match near line 83 and the `create()` match near line 107.
3. **Latency:** if the processor has lookahead or oversampling, report it
   through `crates/rizz-dsp/src/latency.rs` the way the limiter does
   (128 samples). Delay compensation does the rest.
4. **UI:** a card in `crates/rizz-ui/src/views/devices/sound.rs`, plus a
   view-model per U0.
5. **Library and rack:** `apps/rizzdaw/src/session/library/catalog.rs` and
   `apps/rizzdaw/src/session/rack/factory.rs`, wherever kinds are listed.
6. **Chains:** optional factory chains in `crates/rizz-dsp/src/chains.rs`.
7. **Agents:** the CLI catalog picks up descriptors through
   `apps/rizzdaw-cli/src/agent/catalog.rs`. Verify that `rizzdaw-cli actions`
   lists the new controls.
8. **Tests:** spec-number unit tests in the module; a null/bypass test; a
   block-size invariance test (64/256/480/512/4096); an allocation-guard
   test; a save/reopen round-trip.
9. **Docs:** a section in the right `docs/sound-*.md`.

### 4.2 Adding a recipe op

1. Add a schema entry, with an example, to
   `apps/rizzdaw-cli/src/agent/catalog.rs`. The catalog is the contract
   agents read.
2. Dispatch it in `apps/rizzdaw-cli/src/agent/edit.rs` (`match op`). Put the
   implementation in a new file under `apps/rizzdaw-cli/src/agent/edit/`.
3. Validate everything before mutating, and return `Err(String)` with the
   field path, following `automate()`.
4. Tests in `apps/rizzdaw-cli/tests/`: success, every rejection, and
   plan/apply/reopen.
5. Update [agent-guide.md](../agent-guide.md) and the MCP description. The
   integrator wires `scripts/rizz-mcp.py`.

### 4.3 Adding a track or clip extension

1. Pick a reverse-DNS key and version, e.g. `org.rizzdaw.modulators` v1.
   Bound its size; existing extensions use 128 KiB–1 MiB limits.
2. Parse it in the plan compiler (`crates/rizz-engine/src/plan.rs`) into
   immutable plan data. **Never parse JSON on the audio thread.**
3. Treat an unknown version as opaque and inactive. It must survive
   save/reopen untouched.
4. Document the schema in `docs/schema/` if it's user-visible.

## 5. Measuring things

- **Render:** `rizzdaw-cli render <project> <out.wav>` (see `--help`).
- **Analyze:** `rizzdaw-cli analyze <wav>`, and `review` for ranges.
- **Engine tests:**
  `cargo test --locked -p rizz-engine --test rt_safety --test routing_time --test transport`.
- **Full Linux gate:** see [linux-development.md](../linux-development.md).
  Windows uses `scripts/check.ps1`.
- **Performance fixture:** `benches/perf`. It isn't in the gate yet; see Q1.
