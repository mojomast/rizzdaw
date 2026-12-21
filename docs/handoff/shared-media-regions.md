# RE-GAIN-69 — shared-media duplicated regions

Queue item RE-GAIN-69 (input O+N, destination Integrator). Result:
**PASS 6/6** — `docs/handoff/check_shared_media_regions.py`; evidence in
`docs/evidence/shared-media-regions.json`.

Findings:

- duplicated regions carry independent trim/fade/gain values; editing one
  never leaks into the sibling — original byte-identical after reopen
- media identity is content-addressed: both regions reference the one
  hash — divergence cannot duplicate the underlying media
