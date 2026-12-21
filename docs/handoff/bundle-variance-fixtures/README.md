# Bundle variance classifier fixtures (RE-BUNDLE-15)

Synthetic PE/ZIP pairs proving the deterministic package metadata variance
classifier (`docs/handoff/check_bundle_variance.py`) distinguishes:

- **timestamp-only** — DOS time/date fields or PE COFF TimeDateStamp/CheckSum
  fields differ while payloads are byte-identical;
- **order-only** — same members in different central/local order;
- **permissions-only** — external attributes differ, payload identical;
- **payload-drift** — actual content bytes differ (including PE-internal
  drift outside the timestamp/checksum fields, and nested zip-in-zip member
  mutation);
- nested variants of all of the above; the compound control proves timestamp
  noise never masks real drift (compound pair MUST classify payload-drift).

Each pair directory holds `a.zip`, `b.zip` and `expected.json` with the
expected verdict and produced details. The classifier is read-only: inputs
are hash-verified unchanged across classification on every run — it never
normalizes or rewrites shipping bytes.

Use `classify(a_bytes, b_bytes)` from `check_bundle_variance.py` on any two
PE or ZIP artifacts. Verdicts: `identical`, `timestamp-only`, `order-only`,
`permissions-only`, `metadata:<classes>`, `payload-drift`. Validate:
`python3 docs/handoff/check_bundle_variance.py` (12/12).
