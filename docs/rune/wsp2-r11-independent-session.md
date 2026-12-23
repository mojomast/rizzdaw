# Round 11 · Independent musician session

**For a fresh start after F admission on PR #2.** If work already began under the [earlier admission](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7975015792), report the revision and stage and continue that session with its original brief. Do not restart it or run a second build. Use the existing authorized evaluation host. Preserve previous music, renders, scores, executable identities and notes. Keep raw work private. Only sanitized text goes back to coordination.

## Custody before launch

Use a fresh isolated checkout, target and profile, separate writable music folders and an empty output folder. Check usable space first. Keep the executable, project media and evidence on persistent private storage; temporary build intermediates can use the existing approved ephemeral volume. Do not reclaim space. If there is a capacity or containment problem, report it before proceeding.

Use `task/astra093-r11-followup` only at the following identity. Confirm `git rev-parse HEAD 'HEAD^{tree}' 'HEAD^'` and clean `git status --porcelain -uno` in the actual working directory before and after each stage.

```text
a2404045f1a708a9da3b524d5e9460e7093d65c1
01143070286f07d65af94733235cf94de51e3d30
f8d1aca912007df6f0abb373a929daedf12f4c9c
```

Use the installed Rust 1.100.1 toolchain, reference renderer and original locks. From the checkout root with the dedicated target:

```text
cargo build -j1 --release --locked --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio --message-format=json
```

Identify the actual non-test release Studio from Cargo's output. Record the executable SHA-256 and bytes before use and again after the session. Report build readiness and actual display, input and listening conditions. Preserve the same local build through evaluation. Do not consult engineering notes, source, diagnostic scripts or other assessments for guidance.

## Your session

1. **Start unaided.** Use Studio as you would on your own. Record first impressions, decisions, time lost, surprises and any point at which you would normally have stopped. Note prior familiarity separately. Save your initial account before looking for explanations.
2. **Make an original piece.** Begin with a blank project. Compose, arrange and refine a new work entirely through Studio's GUI. Choose the music, instruments and way of working yourself. Use the available instruments in meaningful musical roles. Mix the piece, use routing and automation, and deliver a mix and stems. Save, quit the application completely, reopen cold and check whether your edits and intended delivery survived. Keep unsuccessful attempts in your notes. Do not substitute generated projects, scripted edits, manual document changes or an external editor.
3. **Revisit earlier work.** Use fresh writable copies of your earlier productions. Make musically consequential changes, then save, reopen and export. Describe what changed and whether you would keep the revisions. Check originals are unchanged; keep the copies independent. Report how many productions you attempted, edited, reopened and delivered, including incomplete ones and why.
4. **Give your verdict.** Use the same Round 10 rubric, scales, denominators and comparable tasks. Preserve the earlier scores verbatim. Report both rounds side by side, including individual categories, musician and workspace judgments, and whether you would use this daily. Flag differences in conditions or coverage. State what improved, what regressed, what interrupted musical work, and what you would change first. Independent criticism is welcome.

Keep a short chronology and record the musical result, edits retained, fresh-open outcome, delivery contents and any unexpected writes. Separate what you heard through a monitored path from what you verified via meters, playback indicators or offline output. With virtual output alone, mark listening **unassessed**. Do not change audio settings or use capture devices. Stop on unsafe operation or risk to existing work. Lock your unaided account and scores before any directed follow-up.
