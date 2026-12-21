# RE-CLOCK-172 — Studio monitored manual vs automated M5 over two bars

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`. Actual scratch test driving the
real `StudioInstrument` monitor path with real controller-constructed tracks
(branch untouched). **Result: precise divergence scope established.**

**Bitwise identical**: a track carrying manual M5 base 0.9 plus an automated M5
lane ramping 0→1 over two bars, monitored through `prepare_for_track`, renders
**sample-identical** audio (0/95744 samples differ, maxdiff 0, identical peaks
0.1377) to the same track with no lanes at all.

**Divergence scope, precisely:**
1. Automation playback is **entirely absent** from the monitor path — for both
   rack macro lanes and direct Forge lanes. Preparation strips/neutralizes lanes
   (`macro_lanes::Lanes::default().apply` projection + `ForgeNode::prepare(.., &[])`
   with an empty lane slice; documented in-source: "No score, automation playback
   or track FX are run").
2. The manual macro base applies as a **constant** for the whole monitor.
3. Therefore the audible divergence is not within monitoring at all: it is
   monitor (manual constant) vs score playback (lane ramp). A performer
   monitoring an automated track hears the manual base value, never the lane.

This is consistent design (live monitor must not double-apply score
automation), but worth a conscious confirmation: a track whose manual base
differs from the lane's current value will monitor differently from its
playback.
