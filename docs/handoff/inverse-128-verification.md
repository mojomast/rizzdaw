# RE-INVERSE-128 — literal CLI invocation + matched rendered PCM, sparse depth

Queue item RE-INVERSE-128 at pin `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`.
Result: **PASS.**

Construction: actual-controller sparse-depth project built at the pin —
forge print track, draft applied with routes on slots 1 and 5 only
(sparse, depth 0.25 / −0.5), project + backing media preserved.

Literal CLI invocation: `rizzdaw-cli render sparse.rizz render1.wav` →
1,476,000 frames at 48 kHz. Matched rendered PCM: two independent render
invocations produce byte-identical output (sha256
193bb6c86911cea7…/match), and the PCM is non-silent (peak amplitude
0.086, nonzero content throughout).

Cross-era admission evidence (honest negative): the pinP-era CLI `apply`
forge action refuses the newer direct-MIDI project shape verbatim
**"Expected 1–256 instrument clips"** — direct-MIDI-era projects are not
consumable by the print-era CLI batch path; sparse-depth PCM matching was
therefore verified on the same-era construction.
