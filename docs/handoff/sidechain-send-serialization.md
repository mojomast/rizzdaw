# RE-MUTE-52 — sidechain send / bypass binding serialization

Queue item RE-MUTE-52 (input O+N, destination Linux). Result:
**PASS 11/11** — `docs/handoff/check_sidechain_send_serialization.py`;
evidence in `docs/evidence/sidechain-send-serialization.json`.

Canonical pins (pin N mix/graph.rs): unresolved references degrade with
named warnings, never errors — missing output 'using Final Mix', missing
send target 'send disabled', missing key source 'key disabled', missing
sidechain source 'ducking disabled'. Edge ordering topological with
document-order ties.

Findings:

- muted send + bypassed device key serialize byte-exactly; schema bump
  preserves receiver IDs and all references verbatim
- unresolved send target produces exactly the named warning and the send
  is disabled — never silently retargeted or unmuted
- valid sidechain references resolve to correct receiver indices
- bypassed device keys still resolve — bypass is state, not absence
- unresolved output degrades to Final Mix with warning

Caveat: the muted-send fixture used an unresolved target, so the
mute-preservation assertion is documented-but-weak (passes on the
unresolved branch); a resolved-but-muted send fixture is future work.
