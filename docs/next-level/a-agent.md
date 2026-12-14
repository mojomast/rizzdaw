# A · Agents that can hear, judge and fix

Read [README](README.md), [context.md](context.md) §2 (Agents) and §4.2,
[agent-guide.md](../agent-guide.md), [mcp.md](../mcp.md), and
`crates/rizz-engine/src/analysis*`. All analysis is offline and never runs
in the engine callback.

Research shows that DAW agents fail mostly when translating abstract goals
into concrete edits, and that audio measurement helps only when the
measurements map to actions. This lane builds the measurements (A1–A4),
maps them to fixes (A5, A8), gives agents the ops to apply those fixes (A7),
and proves the whole loop with a weak model (A6).

## A1 — `listen` design (Astra)

Write `docs/listen-design.md`: the descriptor set, algorithms, JSON schema
(`docs/schema/listen.schema.json`), CLI shape, and the red tests that A2–A4
fill in.

- **Command:** `rizzdaw-cli listen <project|wav> [--range BAR:BAR] [--track NAME]`.
  - With a project, it renders through the existing review path (true
    origin) and can also render per-track stems for `--track`.
  - With a WAV, it needs `--bpm` for musical outputs.
- **Framing:** mono (mid) at 200 Hz frame rate, 2,048-sample Hann windows.
  Stereo descriptors use L/R.
- **Bands:**
  - sub 20–120 Hz;
  - low-mid 120–500 Hz;
  - mid 500–2,000 Hz;
  - presence 2–6 kHz;
  - air 6–20 kHz;
  - and the **wobble band**, 150–2,000 Hz.
- **Descriptor families:**
  1. **Spectral** (A2): centroid, flux, roll-off (85%), band energies over
     time, and spectral tilt (a dB/oct regression from 100 Hz to 10 kHz).
  2. **Rhythm** (A2): onsets by flux peak-picking with an adaptive
     threshold; tempo (60–200 BPM) by onset autocorrelation, biased to the
     project tempo when known; beat-grid alignment; and **half-time
     score** (the fraction of snare-band onsets within 30 ms of beat 3).
  3. **Modulation and wobble** (A3): per bar and per beat, the dominant
     periodicity of the wobble-band envelope (in dB, detrended), scored
     against the divisions {1/2, 1/4, 1/4T, 1/8, 1/8T, 1/16, 1/16T, 1/32},
     with confidence and depth (90th − 10th percentile, dB).
  4. **Low end and dynamics** (A4): sub stereo correlation, side/mid ratio
     below 120 Hz, the **sidechain dip** (bass-band dip within 60 ms after
     each kick onset, relative to the preceding 50 ms), crest factor,
     loudness and true-peak estimate (reusing existing code), and the
     **key estimate** (chroma plus K1 profiles).
- **Outputs:** JSON with `summary`, `per_bar` and `per_beat` arrays, all
  numbers with units. Deterministic.

## A2 — Spectral and rhythm descriptors (Flash)

Depends on A1. Owns `crates/rizz-engine/src/analysis/spectral.rs` and
`analysis/rhythm.rs`, with tests.

Implement exactly the A1 definitions. Test on synthetic signals:
- a 1 kHz sine has centroid 1 kHz (±2%);
- a pink-noise tilt is −3 dB/oct (±0.5);
- a click track at 140 BPM is detected as 140 (±0.5);
- a pattern with snare-band bursts on beat 3 scores half-time ≥ 0.9, and a
  backbeat pattern scores ≤ 0.1.

## A3 — Wobble and modulation detector (Flash, Astra review)

Depends on A1. Owns `crates/rizz-engine/src/analysis/wobble.rs`, with tests.

Test on synthetic signals: a saw at 55 Hz through a low-pass whose cutoff
follows a sine LFO.
- 1/8T at 140 BPM is detected as 1/8T, with confidence ≥ 0.8 and the rate
  within ±2%.
- A rate pattern `[1/4, 1/8, 1/8T, 1/16]` is detected per beat in order.
- A steady saw with no modulation reports "none" (confidence < 0.3).
- Depth matches the known modulation (±1.5 dB).

This detector is the acceptance oracle for J1–J3, V12 and M7. Keep it
simple and well tested.

## A4 — Low end, sidechain, dynamics and key (Flash)

Depends on A1. Owns `crates/rizz-engine/src/analysis/lowend.rs` and
`analysis/key.rs`, with tests.

Tests:
- a mono sub gives correlation 1.0; inverted L/R sub content gives −1.0;
- a synthetic duck of 6 dB after each kick measures 6 ± 0.5 dB;
- C-major and A-minor chord loops estimate correctly;
- crest factor for a sine is 3.01 dB (±0.05).

## A5 — `critique` against style targets (Flash)

Depends on A2, A3, A4 and G0. Owns `apps/rizzdaw-cli/src/critique.rs` and
its tests.

`rizzdaw-cli critique <project> --style dubstep [--range …]` compares
`listen` output with the style's `mix.targets` and section expectations. It
emits findings `{id, severity: missing|high|low|ok, measured, target,
where, fix}`. `fix` is a ready-to-plan **recipe snippet**, from the style's
`agent` hints or a built-in table. For example: wobble missing → a `wobble`
op on the bass track; sidechain too shallow → `route` with a larger
`duck_db`.

Tests: a golden finding list for a fixture project with known problems;
a clean project gives no `missing` or `high` findings.

## A6 — Agent evaluation harness (Astra)

Depends on A5, A7 and G6. Owns `tools/agent-eval/`. The scripts in
`scripts/` stay integrator-owned.

- **A model-agnostic loop** against any OpenAI-compatible endpoint. Its
  configuration selects `deepseek-flash` at `https://api.deepseek.com`, or
  the Astra endpoint. Keys come from the environment only.
- **Tools mapped to the CLI:** `actions`, `inspect`, `plan`, `apply`,
  `render`, `listen`, `critique`, `style`. Every run happens in a temporary
  copy, with no network access except the model endpoint.
- **At least 10 prompts**, including J3 dubstep, house pump, DnB reese,
  trap 808 slides, lo-fi chords, "make the drop hit harder" on G7, and
  "fix the muddy low end" on a seeded bad mix.
- **Scoring:** the J-criteria per prompt, tool-call count, wall time, and
  token usage when the API reports it. Results go to
  `docs/evidence/agent-eval/<date>-<model>.json`, with transcripts
  redacted of keys.
- **Replay mode:** recorded transcripts make the harness testable in CI
  without a key. Its unit tests use replay only.
- **Bar for NL1:** J3 passes in ≥ 4/5 runs with DeepSeek Flash as the
  agent. If Flash fails, the eval output must show *which* measurement or
  op blocked it. Those findings become new cards, not excuses.

## A7 — Sound-design ops: `wobble` and `riser` (Flash)

Depends on V9, M5 and M7. Owns `apps/rizzdaw-cli/src/agent/edit/wobble.rs`
and `edit/riser.rs`, with tests.

- **`wobble`:**
  `{"op":"wobble","track":"Bass","pattern":["1/8","1/8","1/8T","1/16"],"step":"1/4","depth":0.7,"vowel":false,"bars":[33,48]}`.
  - If the track has a Forge instrument, it sets an LFO rate pattern on
    `filter1.cutoff`, or on `osc1.pos` too when `vowel` is set.
  - Otherwise it inserts or reuses an Auto Filter (X4) and modulates that.
  - Bars outside the range keep the previous state, using a modulator
    depth automation lane.
- **`riser`:**
  `{"op":"riser","at_bar":25,"bars":8,"style":"noise|pitch|both","to":"drop"}`.
  It creates an FX track with a Forge noise or pitch patch, filter and
  volume automation from M5 generators, and an optional snare roll via K8.
- Tests: the resulting project's `listen` (A3) detects the requested
  pattern in the range; plan/apply/reopen; every rejection path.

## A8 — Intent library (Astra)

Depends on A7.

`rizzdaw-cli intents` lists deterministic, parameterised edit templates,
each mapping a musician's phrase to recipe ops given the current project
(`inspect`). For example:
- "make the drop hit harder";
- "add a fill before bar 33";
- "sidechain the bass to the kick";
- "make the bass talk";
- "clear the mud";
- "widen the chorus";
- "half-time the drums";
- "add a build".

`intents apply <id> --param …` produces a **plan** (never applies
directly), and the existing review shows the measured effect. Design the
template language so Flash builders can add intents later as data.

Tests: each intent's plan for fixture projects (golden), and a no-op when
already satisfied.

## A9 — Agent guide and MCP (Flash; the integrator wires `scripts/rizz-mcp.py`)

Depends on A7, G6 and A5.

- Rewrite [agent-guide.md](../agent-guide.md) around the closed loop:
  **style → plan → apply → render → listen → critique → fix**.
- Add a "Make it wobble" recipe and per-genre cookbooks.
- Document new MCP tools (`rizz_style`, `rizz_listen`, `rizz_critique`,
  `rizz_intents`), which the integrator adds to `scripts/rizz-mcp.py` with
  tests in `scripts/check-mcp.py`.
