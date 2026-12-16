# RizzDAW Next Level — independent AI-agent acceptance evaluation (BB-41)

Run window: 2026-12-15 20:12 – 22:52 America/Toronto (archives are dated 2026-12-16 because the harness names files by UTC date). All numbers below are machine measurements from the official scoring code; nobody listened to any audio.

## Headline
- No official acceptance gate could be evaluated. DeepSeek's official profile (`deepseek-flash` at api.deepseek.com) and Astra were not available. Every run used the harness's `custom` profile, which has no gate (gate = null).
- The closest stand-in is `deepseek-v4.1-flash` via OpenCode Go. It scored J3 2/5 and J7 0/5. That is not a pass against the Flash target (4/5 on each) and must not be read as the official Flash result.
- Across 5 models × 5 attempts, J3 passed 11/25 (44%) and J7 passed 5/25 (20%). Failures stay in the denominator.

## SHAs
- Application baseline: `800e9fbf20a73d8aadee2c6e47810e0ecf88c982` (checkout /tmp/nl-eval/app, detached).
- Harness: `task/T-287-nl-a6` @ `c20431bcdd95baa359900eb62a1c69ced87f518c`. Only `tools/agent-eval` was overlaid. The staged diff against the baseline is README.md, evaluate.py and test_eval.py inside tools/agent-eval and nothing else. Each model/task run used its own fresh clone of that overlaid state at /tmp/nl-eval/co/<model>-<task>.

## Setup results
- Build: `cargo build --release --locked -p rizzdaw-cli` succeeded. It needed rustc 1.100.1 from rustup (the repo pins it; the system cargo 1.85 is too old). The linker also needed a libX11.so symlink supplied through LIBRARY_PATH (/tmp/nl-eval/linkdir). No source was changed. CLI: `rizzdaw-cli 0.9.0`, at /tmp/nl-eval/target/release/rizzdaw-cli.
- Offline tests: 35 tests, OK (log: offline-unittest.log). Replay of tools/agent-eval/replay.json: exit 0 (synthetic master example).
- check_j3.py: exit 0 (technical true, musical true, model_gate null). check_j7.py: exit 0 (technical, musical and isolation true). These are bootstrap checks, not model results.

## Model selection (verified live this run)
- Pi config on the box lists opencode-go (deepseek-v4.1-flash, iceman-contributor-free, subq-savant-1.4-free, muse-ember-1.1-free) and kimi-code (kimi-for-coding).
- Checked against the live OpenCode Go /models endpoint: deepseek-v4.1-flash is genuinely served. OPENCODE_GO_API_KEY returned 200 and OPENCODE_GO_NEW_KEY returned 200. OPENCODE_GO_API_KEY_NEW returned 401 and was not used. All OpenCode Go runs used OPENCODE_GO_API_KEY.
- Not available: Astra (not in any model list), and the official DeepSeek endpoint (no DeepSeek key on the box).
- Selected:
  1. deepseek-v4.1-flash (priority 1 stand-in).
  2. iceman-contributor-free and muse-ember-1.1-free (usual capable models).
  3. glm-5.3-flash (smaller/cheaper model, for accessibility).
  4. kimi-for-coding (Kyle's usual model, via Kimi Code API).
- Dropped: subq-savant-1.4-free. It returned a 400 on the second turn of a tool-call round trip ("input/2/output: must be string") through the chat-completions adapter, so it cannot run through the controlled adapter unchanged.

## Configuration and permissions (no secrets)
- Harness: tools/agent-eval/evaluate.py `--live custom --task j3|j7 --runs 5`, wrapped by /tmp/nl-eval/run_live.py. Consent env RIZZ_EVAL_LIVE=I_AUTHORIZE_MODEL_CALLS was set per run. The key was injected through the process environment and was never put in arguments or files. A grep of every archive, transcript and log for the keys found 0 hits.
- Endpoints: https://opencode.ai/zen/go/v1 for the four OpenCode Go models, https://api.kimi.com/coding/v1 for Kimi. HTTPS chat completions, non-streaming, max_tokens 4096, 90 s socket timeout, 1 MiB response limit, temperature left at the provider default.
- Model context: system message = docs/agent-guide.md + installed `actions` catalog; user message = the exact task prompt. J3 prompt: "Make a 32-bar dubstep drop at 140 BPM with a proper wobble bass that changes rate, a sub, half-time drums and sidechain." J7 prompt: exact text from grading.py.
- Tools given to the model: J3 plan, apply, render, listen, critique. J7: the harness's full J7 tool set (actions, inspect, plan, apply, render, listen, critique, style, per workspace.allowed('j7')) with a 15-call cap. J7's wider set is the harness's own definition, not a departure. No shell, no source and no hints. The cap is 40 calls for J3 and 15 for J7, with failed calls counted.
- Fresh empty temp workspace per attempt, a new session id per attempt, attempts strictly sequential, and no memory between attempts.
- Scoring: unmodified grading.py/evaluate.py score(), re-checked by `evaluate.py --replay` on the DeepSeek J3 archive (exit 1, because it contains failed attempts; the rescoring matched).

## Departures from the official harness
1. `custom` profile with each model's real ID and a base URL, instead of the `deepseek-flash` / `astra` official profiles. There is no gate and no acceptance claim.
2. run_live.py adds an `x-opencode-session: <fresh UUID per attempt>` header. OpenCode Go rejects requests without it (400 MissingSessionID). The same header was sent to Kimi and is harmless there. The request body, caps, validation and scoring are otherwise identical.
3. Attempt temp dirs are kept (delete=False under /tmp/nl-eval/runs/<model>-<task>/) so that WAVs and projects survive. Each is still a fresh, empty directory.
4. One checkout per model/task so that each `docs/evidence/agent-eval/<UTC-date>-custom.json` is exclusive. The DeepSeek J3 run is in /tmp/nl-eval/app. The others are in /tmp/nl-eval/co/.
5. The OpenCode Go models are reached through an OpenAI-compatible endpoint that proxies them, so a model's behaviour could include provider-side prompt handling that I cannot see.

## Summary table
Averages are over the 5 attempts. Tokens are the endpoint-reported total per attempt (prompt tokens dominate, because the full history is resent every turn).

| Model | Version / ID | J3 passed/5 | J7 passed/5 | Avg calls J3 / J7 | Avg time J3 / J7 | Avg tokens J3 / J7 | Principal failure reason |
|---|---|---|---|---|---|---|---|
| DeepSeek V4.1 Flash (stand-in, not the official profile) | deepseek-v4.1-flash | 2/5 | 0/5 | 29.0 / 14.4 | 455 s / 116 s | 1.81M / 0.57M | J3: the per-kick bass dip measured 2.4–2.8 dB against a 3 dB floor, while the critique reported the sidechain as "ok". J7: call budget exhausted by a failed-listen loop, and Parallel built as a group bus instead of a return. |
| Iceman contributor free | iceman-contributor-free | 3/5 | 3/5 | 7.0 / 6.2 | 181 s / 93 s | 0.39M / 0.30M | J3: one 219 s timeout and one run that skipped the wobble and critique. J7: Drum-bus compressor external key never wired (2 runs). |
| Muse Ember 1.1 free | muse-ember-1.1-free | 3/5 | 1/5 | 31.8 / 5.0 | 398 s / 29 s | 1.81M / 0.24M | J3: one run left the wobble undetected after 40 calls, one provider-side incomplete completion. J7: key never wired (2 runs) and incomplete completion on the first turn (2 runs). |
| GLM 5.3 Flash | glm-5.3-flash | 0/5 | 0/5 | 26.8 / 10.4 | 58 s / 77 s | 1.42M / 0.61M | The plan/apply arguments were malformed: it sent bare ops such as {"op":"tempo"} with no fields, and no apply ever succeeded in J3. In J7 its route fields were wrong. |
| Kimi for coding | kimi-for-coding | 3/5 | 1/5 | 31.4 / 9.6 | 360 s / 54 s | 1.69M / 0.37M | J3: dip of 2.4–2.7 dB against the 3 dB floor (2 runs). J7: Parallel built as a group bus instead of a return (2 runs), and incomplete completion after only audio import (2 runs). |

Totals: J3 11/25, J7 5/25.

## Reliability answer (measurements only)
No, not reliably. An ordinary agent using only the documented tools passed J3 in 11 of 25 attempts and J7 in 5 of 25. The best J3 rate is 3/5 for iceman, muse and kimi. The stand-in for Flash is 2/5, below the 4/5 gate even if it had counted. J7 is much worse.

Two caveats matter more than the headline.
- Every J3 pass leans on the built-in `style` op. All 20 non-GLM attempts used the identical call (style dubstep, seed 7, key Fm, roles kick/snare/hats/bass, then sub), copied from the guide's example. That op generates the drums, the wobble bass and the sub. The agent's real contribution is the sidechain depth, the master limiter, and checking. So what the 11 passes show is "an agent can find and run the documented generator and tune a duck", not independent musical authorship. All the passing projects come out near-identical by construction. They are editable (valid .rizz revisions that reopen under inspect), and the judge accepts them, but I have not listened and cannot say whether they are convincing.
- The failures are mostly not musical. They come from a hidden judged metric, ambiguous prompt wording, opaque error messages and a thin argument schema (details below).

## Individual attempts
See `summary_tables.md` in this folder (also appended below).

## Failure classification
- Inadequate feedback (the largest J3 cause; DeepSeek 3, Kimi 2 of the J3 fails): the judge needs the processed Bass tap to dip at least 3 dB at 60 ms after every master kick, and the weakest one counts. The `critique` tool reports a different metric, the master sidechain dip (target 3–9 dB), and marks it "ok" at about 8.8 dB. Agents tuned that number until it read ok, then failed the judged one at 2.4–2.8 dB. Passing runs cleared the floor narrowly (3.06 and 3.29 dB).
- Confusing documentation or prompt (J7: kimi 1 and 5, glm, deepseek 4): the prompt says "Send Drums pre-fader to Parallel (crush)" but never says Parallel must be a return track. The judge requires role Return for Space and Parallel and role Group for the Drum bus. Agents using `bus role:group` for Parallel fail `routing_roles`. A related ordering trap: DeepSeek attempts 3 and 5 put the tempo op after the audio imports. The saved clips then no longer lined up with the 3-bar fixture, and every later `listen` failed with a bare "listen_failed" (confirmed on a diagnostic copy: "--range: expected complete bars inside the source"). The harness hides that message, so the agent could not diagnose it and burned its calls on retries (excessive tool calls).
- Compressor external key not wired (iceman 2, muse 2): the agents inserted a compressor on the Drum bus but did not make a valid key route, or put the key on the wrong device. The `compressor_key` check failed. Classify as documentation/discoverability, since nothing flagged the missing key.
- Invalid schema or misunderstood arguments (GLM, 10/10 attempts): the tool schema gives the model only `op` for each action item, with no field shapes (the fields live only in the catalog text). GLM sent op names with no fields (40 consecutive invalid_arguments in 3 J3 runs), and in J7 made repeated route-field errors (unknown field names such as volume_db, attack_ms and db). This is a mix of a weak model and a thin schema.
- Model or provider limitations: `incomplete_completion` (muse J3 5, J7 2 and 5; kimi J3 3, J7 2 and 3). The harness only records that the provider returned a finish reason other than tool_calls or stop. It does not record which one. My guess is a length stop at max_tokens=4096, but I can't confirm that from the archives. DeepSeek's J3 attempt 1 hit the 40-call cap, and iceman J3 attempt 1 hit a 90 s socket timeout (TimeoutError): both are in the denominator.
- Excessive tool calls: DeepSeek J7 attempts 1 and 3 went to 16 calls, over the cap of 15, and were rejected as call_limit. Also, J3 runs spend 20–37 calls iterating render/listen/critique loops.
- Incorrect musical decisions: muse J3 attempt 1 and iceman J3 attempt 2 (wobble_bar_ratio 0.0, detected_rates 0) overrode the style's wobble or mis-set the pattern. Beat-three ratio also failed in DeepSeek 1 and iceman 2.
- Missing operation: none found. Application bug: none found (check_j3 and check_j7 pass on the scripted solution). Evaluation infrastructure failure: none beyond the OpenCode Go session header (fixed identically for everyone before the first attempt) and one timeout.

## Ranked changes that would make weaker models succeed
1. Make `critique` report the judged metric: the weakest per-kick dip on the processed Bass tap at 60 ms, with a "low" severity and a fix suggestion when it is under 3 dB. Right now the agents are optimizing a different number.
2. Return the real CLI error message from failed `listen`/`critique` (for example "expected complete bars inside the source"), instead of a bare `listen_failed`.
3. Make op ordering robust: have `audio` re-fit imported clips when `tempo` changes later in the same recipe, or have plan warn when tempo comes after the imports.
4. Put per-op field schemas (required fields, enums) into the plan/apply tool schema, not just the catalog text. That would have prevented GLM's empty ops and the route-field guessing.
5. Say plainly in the guide and J7 prompt that a send target such as Parallel/Space is a return (`add_return`), and a group bus is only for output routing. Add a worked J7-style example with the compressor external-key route (`route ... key:[{device,from,tap}]`).
6. Make `plan` flag a compressor with no key route, and flag a duck referencing a muted or missing source.
7. Record and surface the provider finish reason (length vs. other) and let the harness retry-free resume or raise the output budget, so `incomplete_completion` can be told apart from model failure.
8. Cache-friendly context: each J3 run resends about 1.4–2.6M prompt tokens. A smaller catalog, or a way to request only the ops needed, would cut cost and failures in weak models.
9. Add a one-call "dubstep drop" intent, since every passing run was this one recipe (the A8 intents library describes it), so that the agent does not have to rediscover it.

## Artifacts
- Delivery folder: /tmp/nl-eval/deliver
  - archives/<model>-<task>.json: machine-readable evidence archives (also rescorable with `evaluate.py --replay`) and <model>-<task>.progress.jsonl.
  - transcripts/<model>-<task>/attempt-N.{md,json}: redacted transcripts (redaction done by the harness's clean(); verified free of keys).
  - final_wavs/ (50 files) and final_projects/ (.rizz plus .rizz.json, 84 files): the last render and the last saved revision of each attempt. Some attempts never applied or rendered anything, so they have none.
  - summary_tables.md, the wrapper and scripts, and the offline test, replay and bootstrap logs.
- Full attempt workspaces (every revision, every render, the Forge media): /tmp/nl-eval/runs/<model>-<task>/rizz-eval-*/, linked from /tmp/nl-eval/evidence/<model>-<task>/attempt-N-workspace (about 3.9 GB).
- Per-model archives also exist in each checkout under docs/evidence/agent-eval/ (the DeepSeek J3 one is in /tmp/nl-eval/app).

---

## Per-attempt details
| Model | Version/ID | J3 | J7 | Avg calls J3/J7 | Avg time s J3/J7 | Avg tokens J3/J7 (total) |
|---|---|---|---|---|---|---|
| DeepSeek V4.1 Flash (OpenCode Go; NOT the official deepseek-flash profile) | deepseek-v4.1-flash | 2/5 | 0/5 | 29.0 / 14.4 | 455 / 116 | 1,811,464 / 568,519 (11,899,915) |
| Iceman contributor free | iceman-contributor-free | 3/5 | 3/5 | 7.0 / 6.2 | 181 / 93 | 385,277 / 304,318 (3,447,976) |
| Muse Ember 1.1 free | muse-ember-1.1-free | 3/5 | 1/5 | 31.8 / 5.0 | 398 / 29 | 1,811,091 / 244,503 (10,277,969) |
| GLM 5.3 Flash | glm-5.3-flash | 0/5 | 0/5 | 26.8 / 10.4 | 58 / 77 | 1,422,848 / 614,585 (10,187,167) |
| Kimi for coding (Kimi Code API) | kimi-for-coding | 3/5 | 1/5 | 31.4 / 9.6 | 360 / 54 | 1,693,856 / 372,862 (10,333,592) |

### deepseek-v4.1-flash J3 (2/5)
- attempt 1: FAIL, calls 40, 590s, tokens 2602533, failed: beat_three_ratio, weakest_kick_dip_db_60ms, wobble_bar_ratio
- attempt 2: FAIL, calls 20, 342s, tokens 1191882, failed: weakest_kick_dip_db_60ms
- attempt 3: PASS, calls 29, 405s, tokens 1754388
- attempt 4: PASS, calls 21, 427s, tokens 1304692
- attempt 5: FAIL, calls 35, 513s, tokens 2203825, failed: weakest_kick_dip_db_60ms

### deepseek-v4.1-flash J7 (0/5)
- attempt 1: FAIL, calls 16, 83s, tokens 463846, failed: call_limit, parallel_peak_dbfs
- attempt 2: FAIL, calls 15, 119s, tokens 793756, failed: missing_routing_ops, routing_roles
- attempt 3: FAIL, calls 16, 178s, tokens 419085, failed: call_limit, missing_routing_ops, master:listen_failed, Space:listen_failed, Parallel:listen_failed, Bass:listen_failed ...
- attempt 4: FAIL, calls 10, 87s, tokens 528053, failed: routing_roles
- attempt 5: FAIL, calls 15, 115s, tokens 637855, failed: master:listen_failed, Space:listen_failed, Parallel:listen_failed, Bass:listen_failed, Pad:listen_failed, Kick:listen_failed ...

### iceman-contributor-free J3 (3/5)
- attempt 1: FAIL, calls 6, 219s, tokens 296528, failed: TimeoutError, integrated_lufs
- attempt 2: FAIL, calls 6, 202s, tokens 369463, failed: beat_three_ratio, critique_complete, wobble_bar_ratio, detected_rates
- attempt 3: PASS, calls 8, 167s, tokens 441107
- attempt 4: PASS, calls 6, 163s, tokens 383009
- attempt 5: PASS, calls 9, 155s, tokens 436280

### iceman-contributor-free J7 (3/5)
- attempt 1: PASS, calls 7, 89s, tokens 293189
- attempt 2: FAIL, calls 6, 87s, tokens 290256, failed: compressor_key
- attempt 3: PASS, calls 7, 97s, tokens 355402
- attempt 4: FAIL, calls 5, 87s, tokens 290522, failed: compressor_key
- attempt 5: PASS, calls 6, 106s, tokens 292220

### muse-ember-1.1-free J3 (3/5)
- attempt 1: FAIL, calls 40, 487s, tokens 2580992, failed: wobble_bar_ratio, detected_rates
- attempt 2: PASS, calls 29, 342s, tokens 1649729
- attempt 3: PASS, calls 32, 491s, tokens 1359029
- attempt 4: PASS, calls 28, 320s, tokens 1994524
- attempt 5: FAIL, calls 30, 350s, tokens 1471180, failed: incomplete_completion

### muse-ember-1.1-free J7 (1/5)
- attempt 1: FAIL, calls 5, 33s, tokens 344893, failed: compressor_key
- attempt 2: FAIL, calls 1, 24s, tokens 51686, failed: no_successful_apply, no_musical_edit, missing_routing_ops, incomplete_completion, master:listen_failed, Space:listen_failed ...
- attempt 3: FAIL, calls 11, 38s, tokens 425372, failed: compressor_key
- attempt 4: PASS, calls 7, 30s, tokens 349054
- attempt 5: FAIL, calls 1, 22s, tokens 51510, failed: no_successful_apply, no_musical_edit, missing_routing_ops, incomplete_completion, master:listen_failed, Space:listen_failed ...

### glm-5.3-flash J3 (0/5)
- attempt 1: FAIL, calls 1, 14s, tokens 103146, failed: no_successful_apply, no_musical_edit, missing_drop_ops, master:listen_failed, critique:critique_failed, critique_revision_mismatch ...
- attempt 2: FAIL, calls 40, 72s, tokens 2095323, failed: no_successful_apply, no_musical_edit, missing_drop_ops, master:listen_failed, critique:critique_failed, critique_revision_mismatch ...
- attempt 3: FAIL, calls 13, 35s, tokens 725221, failed: no_successful_apply, no_musical_edit, missing_drop_ops, master:listen_failed, critique:critique_failed, critique_revision_mismatch ...
- attempt 4: FAIL, calls 40, 87s, tokens 2094072, failed: no_successful_apply, no_musical_edit, missing_drop_ops, master:listen_failed, critique:critique_failed, critique_revision_mismatch ...
- attempt 5: FAIL, calls 40, 80s, tokens 2096479, failed: no_successful_apply, no_musical_edit, missing_drop_ops, master:listen_failed, critique:critique_failed, critique_revision_mismatch ...

### glm-5.3-flash J7 (0/5)
- attempt 1: FAIL, calls 9, 82s, tokens 583366, failed: routing_roles, bass_send_db, pad_send_db, different_levels
- attempt 2: FAIL, calls 6, 55s, tokens 393654, failed: space_peak_dbfs, parallel_peak_dbfs, routing_roles, return_order, bass_send_db, pad_send_db ...
- attempt 3: FAIL, calls 15, 86s, tokens 872923, failed: missing_routing_ops, sidechain_dip_db, space_peak_dbfs, parallel_peak_dbfs, routing_roles, drum_fader ...
- attempt 4: FAIL, calls 7, 62s, tokens 454387, failed: parallel_peak_dbfs, routing_roles, parallel_crush, missing_or_invalid:sends
- attempt 5: FAIL, calls 15, 100s, tokens 768596, failed: no_successful_apply, no_musical_edit, missing_routing_ops, master:listen_failed, Space:listen_failed, Parallel:listen_failed ...

### kimi-for-coding J3 (3/5)
- attempt 1: PASS, calls 29, 348s, tokens 1773768
- attempt 2: PASS, calls 37, 415s, tokens 1641802
- attempt 3: FAIL, calls 22, 267s, tokens 986761, failed: incomplete_completion, weakest_kick_dip_db_60ms, critique_complete, wobble_bar_ratio, detected_rates
- attempt 4: PASS, calls 32, 357s, tokens 1652452
- attempt 5: FAIL, calls 37, 415s, tokens 2414497, failed: weakest_kick_dip_db_60ms

### kimi-for-coding J7 (1/5)
- attempt 1: FAIL, calls 9, 55s, tokens 615275, failed: routing_roles
- attempt 2: FAIL, calls 4, 45s, tokens 160412, failed: missing_routing_ops, incomplete_completion, Space:listen_failed, Parallel:listen_failed, clipped_samples, true_peak_estimate_dbtp ...
- attempt 3: FAIL, calls 10, 57s, tokens 218737, failed: missing_routing_ops, incomplete_completion, Space:listen_failed, Parallel:listen_failed, clipped_samples, true_peak_estimate_dbtp ...
- attempt 4: PASS, calls 11, 50s, tokens 367845
- attempt 5: FAIL, calls 14, 62s, tokens 502043, failed: routing_roles
