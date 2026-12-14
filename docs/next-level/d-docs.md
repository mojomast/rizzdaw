# D · Docs, website and release train

## D1 — User and agent docs, website tour for NL1 (Flash)

Depends on A9, G6 and V10. Write or update:
- `docs/forge.md` (users) and `docs/forge-design.md` (from V0; link only);
- `docs/modulation.md`;
- `docs/sound-bass.md` (X9);
- `docs/styles.md`;
- `docs/listen.md` (A-lane commands and the meaning of each descriptor);
- [agent-guide.md](../agent-guide.md) (A9 owns the agent sections);
- website pages under `website/`: a "Make it wobble" tour with the G7
  demo, screenshots supplied by the Windows agent, and honest
  release-status text.

The docs follow the existing style: short sentences, exact UI labels, and
no claims beyond the evidence. Tests: the website build script passes, and
links resolve.

## D2 — Release train and Windows handoffs (integrator)

For each milestone:
- create `preview/next-level-<milestone>` from the accepted cards, in
  dependency order;
- run the milestone gate ([verification.md](verification.md));
- write `docs/evidence/next-level-<milestone>-linux.md` and
  `docs/handoff/next-level-<milestone>-windows.md`;
- open a PR into `main` for the Windows agent to integrate.

**Never tag or publish from Linux.** Suggest the owner ship NL1 as a GitHub
**pre-release**.
