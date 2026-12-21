# RE-TEMPLATE-164 — Welcome templates and cancelled dirty prompt at T

Pin `22c93038f259896e3110189e815e0c7b64fa8b74` (input T exact), warm target,
verification only, no real-home writes (all harness runs sandboxed; scratch
roots under temp). **PASS with one environmental artifact.**

- `--bin studio templates::` **3/3 PASS** — both Welcome template flows create
  configured projects.
- `--bin studio welcome` **14/14 PASS** under a dedicated TMPDIR. At the
  default TMPDIR 10/14 fail — **the known /tmp-is-internal environmental
  artifact** (same root cause as RE-PHRASE-99: recents/visible-path filtering
  treats the harness temp tree as internal when it lives directly under /tmp).
  Already reported to Linux; corrected in a later pin. Not a product defect.
- `--bin studio session::` **9/9 PASS**; `dirty_close_save_as_completes_and_continues`
  covers the cancelled dirty prompt exactly: neither cancellation nor empty
  names save, nothing is written, Close is never consumed, project stays dirty.
- Portal-less Linux: the entire harness is headless/portal-free by construction —
  all of the above ran without any portal.

No changes to the real home directory were made or needed.
