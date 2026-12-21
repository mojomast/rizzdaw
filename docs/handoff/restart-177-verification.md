# RE-RESTART-177 — device-rate invalidation and re-preparation

Pin `bcd2735a8be6e099c9806426ade4c4349539e7a5`, real controller with null-audio
engine. **PASS.**

- Device rate 48000; installing a worker voice prepared at 44100 is refused
  verbatim `Audio device rate changed · play again` — a foreign-rate voice
  can never enter the monitor lane.
- Re-preparation at the device rate is accepted immediately after, and the
  lane is not wedged by the refused attempt: monitor input publishes normally.
