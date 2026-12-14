# K · Composition and MIDI tools

Read [README](README.md), [context.md](context.md), [groove.md](../groove.md),
[compose.md](../compose.md) and [studio.md](../studio.md). The piano roll is
in `apps/rizzdaw/src/midi/roll*`, generation in `apps/rizzdaw/src/midi/generate.rs`
and `crates/rizz-engine/src/compose.rs`.

## K1 — Scale and key model (Flash)

Owns new `crates/rizz-engine/src/music/scale.rs`, or a path the
orchestrator assigns, with its tests. **Don't** put it in the `rizz-core`
public contracts.

- **Scales:** major, natural minor, harmonic minor, melodic minor, dorian,
  phrygian, lydian, mixolydian, locrian, major and minor pentatonic, blues,
  whole-tone, chromatic, phrygian dominant, and Hungarian minor.
- **API:**
  - `degree_to_key(root, scale, degree, octave)`;
  - `snap(key, root, scale, direction)`;
  - `contains`.
- **Key detection:** correlate the duration-weighted pitch-class histogram
  against published major and minor key profiles (cite the source),
  returning the top 3 with scores.
- **Project key:** stored as a project extension `org.rizzdaw.key` v1, as a
  root and a scale name.
- **Tests:** every scale's interval table; snapping at boundaries;
  detection returns C major for a C-major scale run and A minor for an
  A-harmonic-minor run.

## K2 — Scale lock and highlight in the piano roll (Flash)

Depends on K1 and U0. Owns the roll view-model and drawing in
`apps/rizzdaw/src/midi/roll/`.

- Show the key, highlight in-scale rows, and add **Lock to scale**: drawn
  and moved notes snap; out-of-scale notes are shown in red and can't be
  placed while locked.
- **Fold to scale** hides out-of-scale rows.
- Transposing by scale degrees keeps notes in key.
- Tests: view-model unit tests for draw, move and transpose under lock.

## K3 — Chord tool (Flash)

Depends on K1. Owns `apps/rizzdaw/src/midi/chords.rs` and its tests.

- **Stamp:** a chord by scale degree, with quality from the key (triad,
  7th, sus2, sus4, add9), inversion 0–3, voicing (close, open, drop-2,
  spread) and octave.
- **Strum:** 0–120 ms, up or down.
- **Progression presets per genre**, from G0 style packs, and a "chord
  track" lane showing the chord names detected over the clip.
- Tests: degree, quality and inversion produce the exact keys; strum
  offsets the starts as specified.

## K4 — Slide notes and per-note expression, pattern v2 (Astra)

Depends on V5.

- **Pattern format:** define `org.rizzdaw.pattern` **v2** with optional
  per-note `slide` (glide into the next overlapping note, with a time), and
  per-note pitch and pressure curves of up to 16 points each.
- **Migration:** v1 reads unchanged. A v2 pattern with no expression is
  written as v1 for maximum compatibility; document this.
- **Playback:** Forge glides (with V5 legato). Hosted instruments receive
  per-note pitch bend events where the format supports it, and channel
  pitch bend in mono mode otherwise. Inspire ignores v2 fields and renders
  as before.
- **Deliverables:** a CR draft for the format (owner pre-approved), the
  schema, parser changes in `synth.rs` and `instrument.rs` under an
  integrator lease, and the piano roll editing UI hooks handed to a Flash
  follow-up (listed in the handoff).
- **Tests:**
  - an 808 slide C1→G1 over 200 ms reaches G1 at 200 ms (±1 ms) on Forge;
  - v1 projects are byte-identical after save;
  - Inspire renders are unchanged.

## K5 — MIDI effects (Flash, Astra review for engine placement)

Depends on K1. Owns `crates/rizz-engine/src/midi_fx/` and its tests.

MIDI effects run at **plan compile time**, on the note list, before the
instrument edge compiler. They're never computed on the audio thread.

- **Arp:** up, down, up-down, random (seeded), chord, and as played. Rate is
  a division, with gate, octaves 1–4 and swing.
- **Chord:** adds intervals, or scale degrees when a key is set.
- **Scale:** quantizes to the project key.
- **Note Repeat / Ratchet:** a division, a count and a velocity ramp.
- **Velocity:** a curve, a range and seeded random.
- **Humanize:** seeded timing ± and velocity ±.

They're stored in a track extension `org.rizzdaw.midi-fx` v1, with up to 8
per track. They work for Forge, Inspire clips and hosted instruments alike.
Tests: each effect's output note list for given inputs (exact); seeded
random repeats; a chain order test.

## K6 — Melodic step sequencer (Flash)

Depends on U0. Owns `apps/rizzdaw/src/midi/steps/` and its view-model.

- 16 or 32 steps (up to 64), each with note (scale-aware when K1 is
  present), gate %, slide (K4 when present), accent and probability.
- Writes and reads the clip pattern; a round trip is lossless for patterns
  the sequencer created.
- Tests: write → read equality; accent maps to velocity +30 (clamped).

## K7 — More compose generators (Flash)

Depends on K1. Owns `crates/rizz-engine/src/compose.rs` additions (a lease)
and `apps/rizzdaw-cli/src/studio.rs` schema entries.

- **New `style` values:** `wobble_bass` (half-time rhythmic bass with rests
  for the drop), `riddim` (repeated short notes with gaps), `808` (long
  notes with slides when K4 is present), `reese` (sustained root
  movement), `pluck`, `hook` (motif plus answer) and `pad`.
- **Scales:** all of K1.
- **Bars:** up to 64.
- **Optional `section`:** `intro|build|drop|break|outro`, which changes
  density and register.
- **Determinism:** generation is seeded by a `seed` field (default 0).
- **Tests:** a golden note list per style and seed; out-of-key notes never
  appear; `bars` larger than the pattern still errors, as today.

## K8 — Euclidean, fill and roll generators for drum racks (Flash)

Owns `apps/rizzdaw/src/studio/drums/generate.rs` and the CLI `rack`
additions (a lease).

- **Euclidean:** E(k, n) with rotation.
- **Fills:** the last 1 or 2 beats of a section — snare rolls at
  1/16 → 1/32, tom runs, a kick drop-out.
- **Builds:** snare density ramps over 4 or 8 bars.
- **Half-time conversion:** move the snare to beat 3 and thin the kick.
- Tests: E(3,8) = x..x..x. (exact); a half-time conversion of a backbeat
  pattern; the fill occupies exactly the requested steps.

## K9 — Clip variations (Flash)

Depends on K7. Owns `apps/rizzdaw/src/midi/variations.rs` and the Ideas
panel hook.

- Generate three variants of a MIDI clip: a rhythm shift, an octave or
  inversion change, and a density change (thin or fill).
- Audition with F1/F2/F3, like the existing Ideas compare. Apply as one
  undo step.
- Tests: each variant transformation is exact for a fixed seed; applying
  and undoing restores the original pattern.
