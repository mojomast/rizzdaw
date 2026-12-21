# RE-SCENE-39 — muted/soloed stem group round trip

Queue item RE-SCENE-39 (input O+N, destination Integrator). Result:
**PASS 11/11** — `docs/handoff/check_scene_roundtrip.py`; evidence in
`docs/evidence/scene-roundtrip.json`.

Domain separation verified on a three-stem group (drums/bass/keys):

- mute/solo edits never touch content identity (clip media hashes and
  positions); mixer state is a separately digestible domain
- transport position/playing independent of both
- undo restores byte-identical mixer state
- Save As leaves the source document untouched; the reloaded document
  carries identical content identity, mixer state and transport state
- sensitivity contrast: media replacement DOES change content identity —
  the digest is not vacuously stable
