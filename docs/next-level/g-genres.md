# G · Style packs: genre-aware starting points

Read [README](README.md), [context.md](context.md) §2 (Content),
[assets-policy.md](../assets-policy.md), `examples/factory/README.md` and
the generator scripts in `examples/factory/`.

**Originality:** style packs describe genre *conventions* (tempo, groove,
arrangement shape, mix targets) using original patterns, presets and
generated sounds. Don't recreate any specific copyrighted song, riff or
artist's signature preset, and don't name packs or presets after artists.

## G0 — Style-pack format, validator and generator (Astra)

Define `examples/styles/<id>/style.json` and the schema
`docs/schema/style.schema.json`:

- **`meta`:** name, description, BPM range and default, `feel`
  (`straight|half-time|double-time|swing:<pct>`), keys commonly used, and
  tags.
- **`tracks`:** role (`kick|snare|hats|perc|sub|bass|lead|pad|chords|fx`),
  source (a drum rack v2 JSON, Forge preset, compose generator spec (K7),
  or a sample), insert chain (by factory chain name or device list),
  modulators (M0 schema) and mix (gain, pan, bus).
- **`sections`:** an ordered list of `{name, bars, energy 0–1, active
  roles, variations}`, e.g. build density ramps and drop roles.
- **`mix`:** buses and sends, sidechain ducks (existing mix-map
  `duck_db`), a master chain, and **targets** used by A5 critique:
  integrated LUFS range, true-peak ceiling, sub mono below X Hz, a
  spectral tilt range, and a sidechain dip range.
- **`agent`:** hints for agents. These are recipe snippets for common
  requests ("make the drop heavier", "add a fill").

Deliverables:
- the schema;
- a validator (`rizzdaw-cli style --check <dir>`, or a Python check under
  `tools/` if the integrator prefers);
- a **generator** that turns a style into a project through existing recipe
  ops (`compose`, `rack`, `forge`, `modulate`, `insert`, `route`, `clip`),
  so every generated project is plain, editable RizzDAW data;
- an example minimal style used by tests.

Tests: schema validation; deterministic generation (same seed → same
project JSON); the generated project renders.

## G1 — Dubstep pack, the flagship (Flash; Astra reviews the listening results)

Depends on G0, V12 and M7.

- **Meta:** 140 BPM, half-time feel, F/E/G minor.
- **Drums:** a half-time kick and snare (snare on beat 3), shuffled
  1/16 hats with ghost notes, and fills from K8 when available.
- **Bass:** a sub (sine Forge patch, mono, < 100 Hz) plus a **mid bass**
  using Wobble presets and **rate patterns** (at least 6 patterns, e.g.
  `1/8,1/8,1/8T,1/16`, `1/4,1/4,1/16,1/16`, `1/8T x4`, and a "talking"
  vowel sweep) on a Squash plus Shaper chain. The sub is ducked by the kick.
- **Sections:** intro 16, build 8 (riser: noise plus a filter sweep via
  `automate` generators, and a snare roll), drop 16, break 8, build 8,
  drop 8.
- **Mix targets:** as in J2.
- **Evidence:** a rendered drop, its `listen` output, and the J2
  measurements.

## G2 — Drum & bass and jungle (Flash)

Depends on G0 and V12.

- 172–176 BPM.
- A two-step breakbeat (using the existing `breaks` rack as a base), a
  reese bass (detuned Forge saws, slow LFO on table position), a sub, and
  pads.
- Sections intro, drop, roller, break.
- Targets: −9 ± 2 LUFS; reese band movement detected.

## G3 — House, techno and UK garage (Flash)

Depends on G0 and V12.

- **House:** 122–126 BPM, four on the floor, offbeat hats, a pumped chord
  stab (Pump 1/4), and an organ or pluck bass.
- **Techno:** 128–134 BPM, rolling bass, rumble (kick → Reverb → Squash →
  ducked), and a hypnotic sequence (K7 `hook` with variations).
- **UK garage:** 130–134 BPM, 2-step swing (55–60%), chopped stab chords
  and a sub bass.

## G4 — Trap and future bass (Flash)

Depends on G0 and V12. K4 is optional, for 808 slides.

- **Trap:** 140–150 BPM half-time, 808 glides (when K4 is present;
  otherwise pitch steps), hat rolls (K8 ratchets) and dark keys.
- **Future bass:** 140–160 BPM, supersaw chords with Pump 1/4, a
  vocal-chop-style pluck (a formant Forge patch), and a build with a riser.

## G5 — Lo-fi hip hop, synthwave and ambient (Flash)

Depends on G0 and V12.

- **Lo-fi:** 70–90 BPM, swing 58%, Crush plus Saturation on the keys bus,
  and vinyl-style noise from a Forge noise patch.
- **Synthwave:** 90–110 BPM, gated snare (Gate plus Reverb), arpeggiated
  bass (K5 Arp) and a detuned lead.
- **Ambient:** 60–80 BPM, long pads with slow Steps modulators, and sparse
  drums or none.

## G6 — `style` op, `new-song --style` and MCP (Flash)

Depends on G0. Owns `apps/rizzdaw-cli/src/agent/edit/style.rs`,
`apps/rizzdaw-cli/src/new_song.rs` additions, and tests. The integrator
wires MCP (`rizz_style`).

- `rizzdaw-cli style list` returns ids, names and BPM ranges as JSON.
- `rizzdaw-cli new-song --style dubstep --key Fm --bars 64 --seed 7 --out <dir>`.
- A recipe op, `{"op":"style","style":"dubstep","section":"drop","bars":16,"at_bar":33}`,
  inserts one section's tracks into an existing project.
- Tests: list, new-song, section insert; validation errors;
  plan/apply/reopen.

## G7 — Showcase: an original dubstep song made the documented way (Flash, Astra listening review)

Depends on G1 and A5.

Build an original 2–3 minute song using only the style generator, recipe
ops and Forge presets: the same route an agent would take. Add Paper
Lanterns-style documentation in `examples/showcase/<name>/`. Render it,
`listen` to it, `critique` it, and fix it until clean. It becomes the
website demo for NL1. **Respect the asset limits:** commit the project and
small stems only if allowed; otherwise commit the project and recipes, and
render on demand.

## G8 — Procedural one-shots for the packs (Flash)

Depends on G0. Extend `examples/factory/sound.py`, or a new
`examples/styles/sound.py`, to synthesise the drums and FX each pack needs:
- half-time kicks with click;
- snares with body and noise;
- risers, downlifters and impacts;
- vinyl and noise beds.

Everything is deterministic from seeds. Committed WAVs follow the assets
policy (short, mono where possible). Tests: regeneration is byte-identical
on Linux; the assets check passes.
