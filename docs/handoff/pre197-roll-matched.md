# RE-PRE-197 complete — all three QA-AMBER-63/ROLL-56 blockers matched red/green

Independent RE regressions, identical test source on both pins:

1. **Toggle click** — red on ee161cdf (step stays 0), green at 034819ea
   (RE-TOGGLE-202, plus corrective's own regression paste red on ee161cdf).
2. **Voice exact entry** — red on ee161cdf (`forge-entry-glide.time` never
   mounts), green at 5a128ddf.
3. **Notched horizontal roll** — red on ee161cdf: one HWHEEL notch moves 3
   bars into the end clamp (uncapped request ~33 bars — QA's exact mechanism);
   green at 5a128ddf: exactly 1 bar per notch. Red required zooming to one
   bar first; unzoomed the whole clip fits and scrolling trivially clamps —
   noted as harness artifact, not product behavior.
