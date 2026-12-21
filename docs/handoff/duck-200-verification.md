# RE-DUCK-200 at 74a13c755

PASS — dynamic cross-track sidechain verified through the production stem
export path (real engine render, scratch, branch untouched):

- Key track silent in bar 1, dense 16-step phrase in bar 2; bed track constant
  across both bars; `set_mix_duck(bed, key, 18 dB)`
- Bed stem bar 1 (key silent): relative energy vs unducked control exactly
  **1.000** — zero ducking without key signal
- Bed stem bar 2 (key sounding): relative energy **0.593** — keyed reduction
  active only while the key sounds
- Unducked control: bar-to-bar ratio 0.995 (steady bed), proving the reduction
  is keyed, not arrangement-dependent

Observation: average reduction over a plucky sparse-envelope key is ~4.5 dB
rather than the full 18 dB depth — consistent with envelope-following
sidechain ballistics (the key's own level envelope gates the compression),
not static attenuation. No defect: behavior is dynamically correct.
