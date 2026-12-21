# RE-WAV-38 — WAV duration/channel-order controls (fallback)

Queue item RE-WAV-38 (FALLBACK, input O, destination Linux). Result:
**PASS 10/10** — `docs/handoff/check_wav_controls.py`; evidence in
`docs/evidence/wav-controls.json`.

Strict parser controls on disposable fixtures:

- float32: exact duration (frames/rate), distinct L/R content returns in
  original channel order
- PCM24: quantization error within 2 lsb, channel order intact through
  24-bit round trip
- rejections verified: short data (truncated payload), frame alignment
  error (data size not divisible by block align), NaN and infinite float
  audio
