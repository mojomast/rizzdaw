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
