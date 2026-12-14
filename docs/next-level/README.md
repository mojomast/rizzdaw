# Next Level · long-horizon development plan

**Proposed work, not a release and not an amendment to the [specification](../SPEC.md).**
Base: `main` at `745e4ab` (v0.9.0). The plan is meant to be carried out by an
orchestrator running many parallel builder agents. It covers four areas:
1. Sound design that holds up in modern electronic music.
2. Modulation that reaches every parameter.
3. Genre-aware starting points.
4. Closed-loop "listening" for agents, plus the usability work that lets a
   first-time musician get there without a manual.
5. Proper routing (multiple pre/post sends, return buses with real
   inserts, sidechain keys on devices and plugins) and a mixer that pops
   out onto a second screen.

Start with [ORCHESTRATOR_PROMPT.md](ORCHESTRATOR_PROMPT.md). That is the prompt
the orchestrator receives. Everything else in this folder is reference
material for it and for the builders it dispatches.

| File | Read it when |
|---|---|
| [ORCHESTRATOR_PROMPT.md](ORCHESTRATOR_PROMPT.md) | You are the orchestrator. Paste it as the system/task prompt. |
| [models.md](models.md) | Choosing between DeepSeek Flash and Astra for a card, briefing a builder, escalating |
| [context.md](context.md) | Any builder: what exists today, where it lives, what is missing, the wiring checklists |
| [acceptance.md](acceptance.md) | Flagship journeys and the measurable targets every milestone is judged by |
| [verification.md](verification.md) | Gates, real-time safety, determinism, performance budgets, Windows handoff |
| [dispatch.json](dispatch.json) | The card board: model tier, prerequisites, owned paths, outcome |
| `q-foundation.md` … `u-ux.md` | The task packets, one per lane (table below) |
| [validate_dispatch.py](validate_dispatch.py) | Run after editing `dispatch.json` (`python3 docs/next-level/validate_dispatch.py`) |

## Why this plan exists

An agent asked to "make a dubstep track" produced something acceptable that
did not wobble. That is a product gap, not an agent failure. Today, every
route to a tempo-locked wobble is blocked:

- **Inspire's LFO is free-running in Hz.** It runs at 0.1–20 Hz and is never tempo-synced
  (`crates/rizz-engine/src/inspire.rs`, field `lfo`, "tenths of a Hz"). It
  is a single sine, with four matrix routes and five destinations. It can't
  change rate per beat.
- **Inspire's filter is spectral, not resonant.** Its "filter" interpolates
  harmonic mip levels (`inspire/voice.rs::Oscillator::filtered`). That's a
  deliberate stateless design, so that seeks need no warm-up. But it can't
  produce the resonant, swept, driven low-pass that defines a wobble.
- **Native synth parameters can't be automated.** Effect automation covers
  effect controls only ([flow-automation.md](../flow-automation.md):
  "Instrument steps … are outside this editor").
- **Rack macros are static.** They have no recorded lane, and auto-pan is the
  only tempo-synced movement ([rizz-rack.md](../rizz-rack.md)).
- **The agent `automate` op is narrow.** It reaches three mix-map lanes
  (`volume`, `pan`, `cutoff`), with at most 1,024 hand-placed points and no
  periodic shapes (`apps/rizzdaw-cli/src/agent/edit.rs::automate`).
- **There are no genre resources.** `compose` styles are `chords`, `arp` and
  `bass` only, the drum presets are `pulse`, `breaks`, `house` and `empty`,
  and there's no dubstep kit, bass preset, arrangement template or mix target.
- **Agents can't hear what they made.** `analyze` and `review` report
  loudness, peak, RMS and correlation, but nothing about modulation, rhythm
  or spectrum over time.
- **Routing is careful but narrow.** One post-fader send per track, fixed
  Echo/Room returns that run their inserts *before* the effect, a duck
  whose key dies when the trigger track is muted, and no external key for
  the Compressor, Gate or plugins (`crates/rizz-engine/src/mix*`,
  [b-routing.md](b-routing.md)).
- **The mixer is stuck in the main window.** It's a dock tab, and nothing
  uses egui's multi-window viewports yet ([w-windows.md](w-windows.md)).

The fix is not one preset. It's a capability stack, and wobble bass is its
first acceptance test:

```
Forge synth (stateful voices, resonant ZDF filters, wavetables, synced LFOs)
  └─ Modulation everywhere (synced modulators on any parameter, macro lanes)
      └─ Effects for bass music (Squash, Shaper, Crush, Auto Filter, Pump …)
          └─ Style packs (Dubstep first) + compose generators for bass/riddim/808
              └─ Agent ops (forge, modulate, wobble, style) + `listen` + `critique`
                  └─ UX: style gallery, unified browser, modulation drag-and-drop
```

## Lanes

| Lane | Packet | Theme | Tier mix |
|---|---|---|---|
| Q | [q-foundation.md](q-foundation.md) | Carry-over debts from the Windows audits; portable math; low-latency WASAPI | Astra-heavy |
| V | [v-forge.md](v-forge.md) | **Forge**: a new native stateful synth (wavetable, ZDF filters, synced LFOs, mod matrix, glide) | Astra core, Flash periphery |
| M | [m-modulation.md](m-modulation.md) | Tempo-synced modulators on any parameter, macro lanes, LFO rate patterns, instrument automation | Astra core, Flash periphery |
| X | [x-effects.md](x-effects.md) | Squash (up/down multiband), Shaper, Crush, Auto Filter, Pump, Freq Shifter, Transient, Formant | Mixed |
| K | [k-compose.md](k-compose.md) | Scales/keys, chord tool, MIDI effects, slides/glide notes, step sequencer, generators | Flash-heavy |
| T | [t-timeline.md](t-timeline.md) | Tempo/time-signature map, clip launcher, time editing | Astra core |
| G | [g-genres.md](g-genres.md) | Style-pack format, Dubstep pack first, then eight more genres, `style` op | Flash-heavy |
| A | [a-agent.md](a-agent.md) | `listen` descriptors (wobble detector), `critique`, intents, sound-design ops, eval harness | Mixed |
| U | [u-ux.md](u-ux.md) | View-model boundary for Rune, first run, unified browser, help, undo history, knob ergonomics | Flash-heavy |
| D | [d-docs.md](d-docs.md) | Docs, website tour, release train | Flash + integrator |
| B | [b-routing.md](b-routing.md) | Up to 8 pre/post sends, Return buses with inserts after the effect, duck v2 with muted ghost key, sidechain keys for Compressor, Gate and plugins | Astra core, Flash periphery |
| W | [w-windows.md](w-windows.md) | Mixer pops out to its own OS window and second monitor, big-screen mixer layout, two-screen workspace layouts | Astra design, Flash build |

There are 98 cards in total: 27 Astra, 69 DeepSeek Flash and 2
integrator-only. [dispatch.json](dispatch.json) is authoritative.
`validate_dispatch.py --summary` prints the current counts.

## Milestones

Use them as integration checkpoints. Each one goes to the Windows agent as a
single preview branch, with a handoff, before any release.

| Milestone | Contents | Gate |
|---|---|---|
| **NL1 · Wobble** (64 cards) | Q1–Q5, Q7; V0–V5, V8–V13; M0–M5, M7; X0–X5, X9; K1, K7, K8; G0, G1, G6, G8; A1–A7, A9; U0–U3, U5; D1; B0–B3, B5–B8; W0–W2 | [acceptance.md](acceptance.md) J1 + J2 + J3 + J7 + J8 pass; Windows handoff |
| **NL2 · Studio** (28 cards) | Q6, Q8; V6, V7; M6; X6–X8, X10; K2–K6, K9; T5; G2–G5, G7; A8; U4, U6–U8; B4; W3 | J4 + J5 pass, plus J7's plugin-sidechain checks; the agent eval harness stays at or above its NL1 bar |
| **NL3 · Time** (5 cards) | T1–T4, U9 (conditional) | J6 passes; the tempo-map migration is proven on every example project |
| Every milestone | D2 (integrator release train) | — |

Release versions are the owner's choice. A natural mapping is NL1 →
`1.0.0-beta.1` as a GitHub **pre-release**. Keep "Latest" for a build that
has had a human listening session.

## Rules that apply to every card

1. **[AGENTS.md](../../AGENTS.md) and SPEC §0.2, §4.1 and §10.2 are binding.**
   Builders copy the SPEC §10.2 standard instruction verbatim.
2. **Inspire and v1 routing stay bit-exact.** Old projects must render identically, so
   Forge is a new instrument, not a rewrite of Inspire. Every existing render
   oracle (Afterglow hash, the showcase PCM, the 0.8.3 parity fixtures) must
   still pass at the end of each milestone.
   
   **The single exception is Q8** (portable math). It deliberately
   re-baselines Linux hashes once, so that Windows and Linux finally agree.
   It runs only after the owner approves the Q4 policy note, and the new
   hashes are recorded in the same change.
3. **Single parameter registry.** Every new controllable value (Forge,
   modulators, effects) is declared once, in a descriptor table with a
   stable key, unit, range, taper, default and help text. Automation, rack
   macros, modulators, the CLI catalog, MCP, the UI and the help cards all
   read that table. A parameter that isn't in the registry doesn't exist.
4. **Musical time drives modulation.** Tempo-synced phase comes from
   transport ticks, not wall-clock time, so loops, seeks, offline renders and
   block sizes all agree. Note-retriggered phase counts from note-on.
5. **Clean room.** Public technique articles and papers can inform design.
   Copy no presets, wavetables, sample content, parameter maps, UI layouts
   or names from commercial instruments. All factory content is generated by
   code in this repository or composed for it.
6. **Assets policy.** Wavetables are built at load time from harmonic recipes
   in source, not committed as binaries. New committed audio stays within
   [assets-policy.md](../assets-policy.md) and `tools/large-assets.txt`.
7. **Contracts go through CRs.** CRs drafted by cards marked "owner
   pre-approved" in [dispatch.json](dispatch.json) (`cr: "preapproved"`)
   may be accepted by the orchestrator acting as integrator on preview
   branches. Cards marked `cr: "owner"` stop at the draft until the owner
   approves it on GitHub.
8. **Framework-free view-models.** New UI logic lives in a view-model with no
   egui dependency, so the Rune experiment can adopt it. egui views stay thin
   (see U0).
9. **One commit per logical change, one branch per card.** No squash
   "combine the tree" commits.
