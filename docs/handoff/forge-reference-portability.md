# Forge musical-reference portability checker

Release Engineering use only (RE-AUDIO-11). Offline conformance evidence for the shared musical reference contract; it does not render audio, rerun hosts, produce packages or authorize distribution.

Validate the exact input pins:

```bash
python3 -B docs/handoff/check_forge_reference_portability.py \
  --repo "${RIZZDAW_REPO:-.}" \
  --browser-revision 3d4b2a915841a6758327c25a004c11078ee27658 \
  --playable-revision 8bd5097a4735f4d2995a71c119b67d812aaa8df8 \
  --lab-revision 84a4d662947d0e2b6dc6fddcbfd26cb9c09f41a2 \
  --json "$OUT/forge-reference-portability.json"
```

Requires Python with NumPy and SciPy (WAV synthesis for the fixture banks only — no rendering).

What it checks:

1. **Reference artifact validity** — `docs/evidence/forge-lab-portable.json` at the lab pin: schema 1, exactly four rates (44100/48000/88200/96000), eight notes per rate with `on < off` inside frames and `velocity_midi == round(velocity × 127)`, 120 BPM transport, 32 comparison rows across programs 0, 17, 32, 64, 66, 79, 97, 126 — all accepted parity (`live_pcm == score_pcm`, no first difference).
2. **Harness contract pinning** — the pinned `forge_lab.py` `compare` implementation compares fields in the order `name < recipe_blake3 < hz < frames < schedule_id < pcm_sha256 < pending_tail` (program/patch/schedule before PCM), binds rows to schedules and block lists at load, and binds wav audio as interleaved LE float32 stereo self-hashing to the row.
3. **Factory identity binding** — all eight referenced program/name pairs match the ordered canonical preset library at both B (factory browser host) and T (playable instrument).
4. **Synthetic rejection evidence** through the pinned `compare` implementation itself (no host reruns):
   - identical synthetic banks accepted 1/1 (positive control);
   - swapped channel order rejected with first-differing-frame evidence (`PCM frame 0 L: …`);
   - non-float32-LE sample format rejected as `Unbound audio`;
   - changed schedule rejected on `schedule_id` before PCM when honestly restamped, and at load binding when the stamp is stale;
   - wrong preset rejected on `name` before PCM and as `Unpaired cases` for a wrong program key;
   - missing frames rejected on the `frames` field before PCM.

The current passing evidence is `docs/evidence/forge-reference-portability-evidence.json`.

Scope limits: the comparison harness trusts report self-consistency except during divergence analysis; these fixtures prove rejection semantics of the pinned compare implementation and reference-artifact validity, not host rendering correctness. Windows/native host comparisons remain QA-REF-11's rows.
