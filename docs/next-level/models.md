# Model routing · DeepSeek Flash for volume, Astra for depth

The orchestrator runs on **Astra**, OpenAI's GPT-6 Astra. Builders come in
two tiers:

| Tier | Model | Use for | Rough share |
|---|---|---|---|
| `flash` | DeepSeek **`deepseek-flash`** (currently served by DeepSeek-V4.1-Flash) through the DeepSeek API | Well-specified, bounded cards: UI on an existing view-model, presets and content JSON, CLI ops that follow an existing pattern, analysis code with given formulas, tests, docs, mechanical refactors | ~2/3 of cards |
| `astra` | Astra subagents in the orchestrator's own harness | Anything touching the audio thread, novel DSP numerics, contracts/CRs, file-format migrations, concurrency, vendored WASAPI, architecture decisions, and **every review of real-time or DSP code** | ~1/3 of cards, plus reviews |
| `integrator` | The orchestrator itself | Root files (`Cargo.toml`, `Cargo.lock`, `deny.toml`, `scripts/`), `rizz-core` public contracts, module roots, shared dispatch tables, merging into preview branches | A few cards |

Flash is several times faster and much cheaper than Astra, so default to
Flash whenever a card can be fully specified. An Astra token is worth
spending where one wrong idea costs a day: real-time safety, numerical
stability, file-format compatibility, and decisions other cards build on.

## Using the DeepSeek API

- **Endpoint (OpenAI-compatible):** `https://api.deepseek.com`, `POST /chat/completions`.
- **Endpoint (Anthropic-compatible):** `https://api.deepseek.com/anthropic`,
  for harnesses that speak that format.
- **Model name:** `deepseek-flash`. The older names `deepseek-v4-flash`
  and `deepseek-v4-flash-vision-exp` still resolve to the same model, so
  use the canonical name.
- **Authentication:** `Authorization: Bearer $DEEPSEEK_API_KEY`. Read the key
  from the environment.
  - Never write it to the repository, a prompt file, a log, evidence or a
    commit.
  - Never pass it to a builder's context. The harness injects it.
- **Reasoning:** for coding cards, enable thinking mode. The API accepts
  `"thinking": {"type": "enabled"}` with `"reasoning_effort": "high"`. Use
  default effort for docs and content cards.
- **Tools:** the chat API supports function tools. Give Flash builders the
  same file, shell and test tools as Astra builders. They need to run
  `cargo` themselves.
- **Harness:** use whichever of these is available, in this order:
  1. **Native model routing** in your harness: provider `deepseek`, model
     `deepseek-flash`, base URL above.
  2. **An OpenAI-compatible coding-agent CLI.** The repository's Linux
     development agent already runs OpenCode. Configure DeepSeek as the
     provider with the base URL and model above, and launch one instance
     per worktree.
  3. **A thin driver script outside the repository**, which loops
     chat → tool calls → results against the endpoint. Don't commit it.
- **Cost and throughput:** DeepSeek bills peak and off-peak rates
  differently. Schedule large Flash waves off-peak when it doesn't block
  anything. Cache-friendly prompts help: keep each card's long, stable
  context (the SPEC §10.2 instruction, `context.md` excerpts and the lane
  packet) as an identical prefix across retries.
- **Data:** the repository is public and open source, so source sent to the
  API is already public. Never send anything from the owner's machine
  outside the repository, such as plugin binaries, user projects, paths
  with personal names, or credentials.

## Choosing the tier for a card

`dispatch.json` assigns a tier to every card. Re-tier only for these reasons:

**Promote to `astra` if any of these is true:**
- the change is reachable from `Engine::process_block`, a render worker,
  `rt.rs`, plan install/retire, or anything with "RT" in its contract;
- it needs a numerical argument: filter stability under modulation,
  anti-aliasing, crossovers, dynamics ballistics, a Hilbert transform, or
  determinism across platforms;
- it adds or changes a serialized format, migration, CR or public `rizz-core`
  type;
- it touches threads, locks, lifetimes or `unsafe`;
- the packet says "decide" or "design" instead of "implement";
- a Flash builder has failed the same card twice (see escalation).

**Keep on `flash` if all of these are true:**
- the owned paths are listed and five or fewer files change;
- the outcome is verified by tests that the packet names, or that the
  builder writes red-first from numbers stated in the packet;
- an existing module already shows the pattern to follow (the packet names it);
- no audio-thread code changes, or the only change is filling in a function
  body behind an interface an Astra card already defined and reviewed.

## Briefing a Flash builder

Flash does well with explicit, bounded, example-led prompts, and drifts
when the goal is vague. Every Flash prompt contains, in this order:

1. The **SPEC §10.2 standard instruction**, verbatim.
2. **Identity:** the real task number, card ID, base SHA, worktree path,
   branch name and `CARGO_TARGET_DIR`.
3. **The card text** from its lane packet, copied whole: the outcome, owned
   paths, steps and acceptance.
4. **The exact pattern to imitate:** one existing file path, and a short
   excerpt of 20–80 lines if the pattern isn't obvious.
5. **The relevant [context.md](context.md) sections, inlined.** Don't make
   Flash browse the whole repository.
6. **The red test** to write first, with the expected numbers taken from
   the packet, never from the implementation.
7. **Commands to run**, exact, with the expected outcome.
8. **Hard limits:**
   - touch only the owned paths;
   - aim for a diff under about 400 lines;
   - no new dependencies;
   - no edits to root files, `scripts/` or `rizz-core` contracts.
   
   If the card can't be done within these limits, **stop and report**.
   Don't widen the scope.
9. **The handoff format** from SPEC §10.5, including "CHECKS RUN" with
   exact outcomes.

Template:

```text
<SPEC §10.2 standard instruction, verbatim>

TASK T-<n> · card <ID> · base <sha> · worktree ../rizzdaw-wt/T-<n> · branch task/T-<n>-<slug>
Use CARGO_TARGET_DIR=../rizzdaw-target/T-<n> and CARGO_BUILD_JOBS=<k>.

GOAL
<card outcome>

YOU OWN (edit nothing else)
<paths>

FOLLOW THIS EXISTING PATTERN
<path> — <one-line reason>
<optional excerpt>

CONTEXT YOU NEED
<inlined context.md excerpts>

DO THIS
1. Write the red test(s): <names, expected numbers>.
2. Implement the smallest change that makes them pass.
3. Run: <commands>. All must pass.
4. Commit each logical step separately.

STOP AND REPORT INSTEAD OF GUESSING IF
- a file outside YOU OWN must change;
- a test expectation contradicts this card;
- you need a new crate, a format change or anything in rizz-core.

FINISH WITH THE SPEC §10.5 HANDOFF.
```

## Briefing an Astra builder

Give Astra the same identity, owned paths and acceptance, plus the full lane
packet and the design questions to settle. Astra cards produce:

- a short design note (`docs/<feature>-design.md`, or a section in the
  card's evidence file) covering alternatives considered and the decision;
- any CR draft;
- **interfaces and red tests that downstream Flash cards can fill in.**
  Shaping work for Flash is part of the deliverable. If a design card ends
  with a vague TODO, the next ten Flash cards fail.

## Reviews

- Every builder's branch gets an independent reviewer, in a fresh context,
  before integration.
- **RT, DSP, format, concurrency and vendored-audio changes** get an **Astra
  reviewer**, whoever built them. The reviewer reads the diff against SPEC
  §4.1, runs the allocation guard and determinism tests, and writes
  `docs/evidence/T-<n>-review-linux.md`.
- **Content, docs and UI cards** without RT impact can be reviewed by a
  second Flash instance with a checklist (see
  [verification.md](verification.md#review-checklists)). The orchestrator
  spot-checks one in five.
- A reviewer never fixes the work it reviews. Findings go back to the builder.

## Escalation

1. A Flash builder **stops and reports**, or its tests fail after its own
   retry. The orchestrator re-briefs it once, with the failure log and a
   narrower slice.
2. **It fails a second time.** Re-dispatch the card to Astra with both logs.
   Record the escalation in the ledger. If a card escalates, its siblings
   are probably under-specified too: tighten their briefs.
3. **An Astra builder says the card is wrong** (the design doesn't hold).
   Stop the downstream cards and fix the packet first. Don't let Flash
   builders work around a broken interface.

## Concurrency and machine limits

- Run at most 12 Flash and 4 Astra builders at once on one Linux host.
  Cap total `CARGO_BUILD_JOBS` at about the core count.
- Give each worktree its own `CARGO_TARGET_DIR`. Shared target directories
  have produced stale-artifact false results in this project before.
- Don't run more than three full workspace test runs at the same time.
  Earlier passes exhausted memory and disk.
- Builders run Linux checks only. Windows verification belongs to the
  Windows agent (see [verification.md](verification.md#windows-handoff)).
