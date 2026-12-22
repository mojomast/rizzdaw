# Musician workflow retrospective through Round 9

**The strongest evidence is for preserving committed work and delivering audio. The weakest link is knowing what actually committed.** A missed gesture, an empty editor over intact MIDI and a crash before checkpoint publication look similar to a musician. They require different evidence.

Source audit: `d39538b44cc913beba730eb5e9d3db0e0bec5e92`, Studio with `workspace-experimental,manifold-experimental`. Paths below are relative to `experimental/rune/src` unless indicated. Receipts are GitHub issue-comment IDs on PR #2 unless qualified. Reviewed paginated comments and historical trees; no new execution. Earlier measurements belong to their named builds.

## Before the musician rounds

- **Agent evaluation.** PR #5 `0d47be0f2d3776e6caf17d6fa84cb4eb004ac317`, receipt 7759644958: app `800e9fbf20a73d8aadee2c6e47810e0ecf88c982`, harness `c20431bcdd95baa359900eb62a1c69ced87f518c`. Custom profiles achieved J3 11/25 and J7 5/25. J3 successes reused a documented generator; J7 frequently missed external keys or confused groups and returns. Scripted reproduction (7793563576) did not establish independent authorship or official acceptance. The feedback discrepancy still matters: `apps/rizzdaw-cli/src/critique.rs:994–1031` evaluates master dips; the historical judge measured the weakest processed bass dip. One cannot certify the other.
- **Windows usability, separate numbering.** Assessment 7820901388 flagged Save As feedback and incomplete interactive coverage. Contributor reports 7824892127/7825142334 on `0d6af6dc0121e50e90514dca86086c58b3919fc4` found startup, dirty-close and Recents failures. At `2b926ee5f8699d7d42e6daf141820161f1634162` (7828361778) Welcome missed recovery and dirty-close Save missed Recents. At `344b566b6339cfd0cbb62a1b6538f52cf0aca3e4` (7830078724) competing checkpoints broke ordering. Isolated R4 passed at `f92979da49343cd9c739439d4b2fa7e89d178b4a` (7840071877). Physical reports 7838243124/7840146838 separately exposed silent first launch and a missing project-home directory defeating native chooser placement. Later default audio worked; redirected-folder coverage remained delegated (7849582544). A pure path test cannot verify OS dialog behavior.

## Historical musician evidence

Early entries combine engineering acknowledgments with the retained `docs/handoff/091-live.md`, `091-principal.md` and `091-queue.md` at `3c65a69d18b45493523a7ada9d9dc6fb03de2c0a`. A dispatch identifies a build, not a completed trial.

| Round and application commit | What the record supports |
|---|---|
| 1 / initial `4c259f8ad58a23fef871fd3a4729ba4dac648bf2` | 7869999808: text focus leaked into commands; empty-track Forge onboarding blocked intent. 7870495603 covers subsequent batch editing, not physical focus. |
| 2 `7e906e2c376feab2eaf8c0fb170e50782b5d11fe` | BABA2 register: destructive print versus assignment, hidden note boundaries, cramped controls, range and relocation confusion. Valid stdin succeeded (#9:7872020184); parser fault unproven. |
| 3 `4f9ccfa92ca69f6f0e7c0910af5c95319457a985` | #7:7872377720 and 7874036722: live instruments retained notes through preset changes; drum and stem helpers limit GUI credit. |
| 4 `ee161cdfba9433e7f185dc741d82415e18f11759` | #7:7874299996 and 7875677631: CLI parity and glide improved; missing portal blocked GUI export. |
| 5 `74a13c755a6e95f081a236416aa33fc260d8164b` | Owner relay 7879648642: follow-up on stem cost, tempo validation and custom bank compatibility. |
| 6 `3a452530d5156897fd35fd58c1068b24e546de14` | 7880173993 pin; principal relay records faster sample-identical delivery, successful cancel/retry and 24 distinct reopened presets. Six intended notes unexplained; fixed audio timing and headroom remained concerns. |
| 7 `302ca335afd2ef5d706b452d556c501e0b0ff8a6` | 7907521526 transition; `docs/release-092/ROUND8.md` at `f22b3def56d39f473404c4331dd057ce59dc627b`: 18 intended, 17 stored, 17 reopened. A shortened duration did not explain the missing event. |
| 8 `05c1b29b8f28283f3b5de97799b96e2beb0df102` | 7913404410: tempo warnings after Undo, preset/stem names and portal-free import corrected; fresh placement counts survived reopen. Corrupt-bank warning untested; orphan prints remained. |
| 9 `ba9bed13d8d36c919f6b9d786eb4b9828583b1f8` | 7948295873: mixing and delivery succeeded; editing, playability, restart and reliability remained partial. Both late reports used silent Linux; subjective listening unassessed. |

## What reaches the current application

**MIDI visibility and intent (D-R9-01/06).** `studio/notes.rs` uses `controller/notes.rs` editable grids or a guarded read-only overview; `notes/ruler.rs` spaces labels. `studio/notes/midi_parity.rs` exercises Editor, Notes and Compose, last-note selection, edit, Undo/Redo and controller save-copy/reopen. The genuine CLI 396-note case is ignored by default; #9:7951265321 records explicit execution at `debfe99ba9591aed14dbd84bd218b80e4f99baa6`. This covers canonical data and 1080p geometry, not every scale or historical gesture. Margin probes (#7:7890263641) showed no write; neither earlier discrepancy proves serialization loss.

**Instrument identity (02).** Devices → `studio/fx/forge_button.rs` toggles existing instruments and directs eligible synth clips to Browser. `controller/forge.rs::check_forge_assignment` guards conversion. `studio/fx.rs:4386` tests lock, stale press, Undo and assignment; controller tests separately reopen retained edits and preset identities. Explicit assignment still differs from printing.

**Tempo and last attacks.** The tempo readout submits through `studio/edit.rs:859` to `controller/transport.rs::set_tempo`. Live patterns follow the new clock; fixed audio keeps absolute duration. Frozen tracks require thawing, retained Forge prints require a new print, and comp cuts block the change. These refusals protect saved state. `controller/notes.rs:1780–2002` covers late attacks in export, slower MIDI after reopen and refusal for a bound print. This does not establish automatic stretching of arbitrary audio.

**Open and save (03).** `studio/session.rs` routes chooser errors to `session/path_entry.rs`; cancellation stays cancellation. Tickets reject superseded replies. `save_current` uses an adopted target or Save As. `controller/save.rs` tests replacement between writing and adoption; `studio/session.rs:1346–1532` covers in-place Save, dirty-close continuation and relocated Recents. A successful file write alone says nothing about finding the project next launch.

**Interruption (04).** `bin/studio.rs:961` polls `controller/recovery.rs`: first eligible committed edit immediately schedules a worker; subsequent starts coalesce over ten seconds. No synchronous journal guarantee. `studio/session/recovery_flow.rs` interrupts after publication, checks Welcome discovery, sibling rescue, unchanged originals and saved-baseline suppression. Earlier successful recovery cannot exclude loss before publication.

**Delivery and leftovers (05).** `studio/output.rs` accepts portal-free destinations, rejects external slots for stems and reports clipping after master gain. `controller/export.rs` tests aligned stems and reopened compensation. Separate RC comparison 7920564521 at `98411874427c608922ab8bd86458a50713a3e79d` verified repeat rendering and local collect/move/reopen. `controller/generated.rs` now scopes new prints by project identity; ownership permits creation, not garbage collection. Old and superseded media still consume storage.

**Restart (07/08).** `studio/welcome.rs:650` distinguishes development builds. `studio/float.rs:209` defers restoration until after Welcome and suppresses it for flag-driven launches. Joined-window restart needs native evidence; scripted layout checks alone miss it. Windows joined restoration (#8:7955360503, `debfe99ba9591aed14dbd84bd218b80e4f99baa6`) and Linux interrupted recovery through export (#9:7965283843, `0c8c38715fc7984f355f88d05300876d849eb2f5`) are predecessor evidence. No exact-tip end-to-end desktop or listening verdict follows.
