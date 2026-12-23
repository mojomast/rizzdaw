//! Executing a claimed plan: clip rendering, device chains, mixing, delay
//! compensation and metering (R-ENG-01..05, R-RT-03, R-DSP-06).
//!
//! Every function here runs on the audio thread and is allocation-free
//! (R-RT-01).

use std::sync::atomic::Ordering;

use rizz_core::engine_api::{MeterFrame, MeterTarget};
use rizz_plugin_clap::PluginTransport;

use crate::plan::{
    ClipSource, DevLoc, DeviceInfo, DeviceProc, DeviceRt, Input, MIX_PAN_SLOT, MIX_VOLUME_SLOT,
    MasterRt, RenderPlan, RtState, TrackInfo, TrackRt, volume_to_linear,
};
use crate::rt::{MeterReading, pan_gains};

/// Replaces non-finite samples with 0.0 and returns how many were replaced
/// (R-RT-03).
#[inline]
pub(crate) fn scrub(l: &mut [f32], r: &mut [f32]) -> u64 {
    let mut n = 0;
    for s in l.iter_mut().chain(r.iter_mut()) {
        if !s.is_finite() {
            *s = 0.0;
            n += 1;
        }
    }
    n
}

fn push_meter(
    meters: &mut rtrb::Producer<MeterFrame>,
    target: MeterTarget,
    (peak_l, peak_r, rms_l, rms_r): MeterReading,
) {
    // Full queue: the UI is not draining; drop the frame (never block).
    let _ = meters.push(MeterFrame {
        target,
        peak_l,
        peak_r,
        rms_l,
        rms_r,
    });
}

/// Zeroes the first `n` samples of every track source buffer.
pub(crate) fn clear_sources(rt: &mut RtState, n: usize) {
    if !rt.positions.is_empty() {
        rt.positions[..n].fill(-1);
    }
    for t in &mut rt.tracks {
        t.l[..n].fill(0.0);
        t.r[..n].fill(0.0);
    }
}

/// Writes clip audio for a representable timeline segment into the track
/// buffers at `offset` (R-ENG-01, R-ENG-02). Later clips in sort order
/// overwrite earlier ones ("latest wins") except for explicit crossfades.
pub(crate) fn render_clips(
    plan: &RenderPlan,
    rt: &mut RtState,
    offset: usize,
    segment: std::ops::Range<i64>,
) {
    if !rt.positions.is_empty() {
        for (slot, sample) in rt.positions[offset..].iter_mut().zip(segment.clone()) {
            *slot = sample;
        }
    }
    for (info, trt) in plan.tracks.iter().zip(&mut rt.tracks) {
        info.clip_index.visit(&info.clips, &segment, |c| {
            let a = segment.start.max(c.start);
            // The compiler bounds len by both end - start and frames - src.
            let b = segment.end.min(c.start + c.len);
            if a >= b {
                return;
            }
            let k = a - c.start;
            let src = c.src + k as usize;
            let first = offset + (a - segment.start) as usize;
            let limit = first + (b - a) as usize;
            let l = &mut trt.l[first..limit];
            let r = &mut trt.r[first..limit];
            let write = |l: &mut [f32],
                         r: &mut [f32],
                         k: i64,
                         src: usize,
                         (ch_l, ch_r): (&[f32], &[f32])| {
                for (i, (left, right)) in l.iter_mut().zip(r).enumerate() {
                    let frame = k + i as i64;
                    let g = c.gain_at(frame);
                    let x = ch_l.get(src + i).copied().unwrap_or(0.0) * g;
                    let y = ch_r.get(src + i).copied().unwrap_or(0.0) * g;
                    if frame < c.crossfade {
                        // The outgoing source, including gain and its own fades,
                        // is already in this track's buffer. No RT scratch needed.
                        let phase = frame as f64 / c.crossfade as f64;
                        let (incoming, outgoing) = (phase * std::f64::consts::FRAC_PI_2).sin_cos();
                        *left = *left * outgoing as f32 + x * incoming as f32;
                        *right = *right * outgoing as f32 + y * incoming as f32;
                    } else {
                        *left = x;
                        *right = y;
                    }
                }
            };
            match &c.source {
                ClipSource::Media(buf) => {
                    let ch_l = buf.channel(0);
                    let ch_r = if buf.channel_count() >= 2 {
                        buf.channel(1)
                    } else {
                        ch_l
                    };
                    write(l, r, k, src, (ch_l, ch_r));
                }
                ClipSource::Paged(id, _) => {
                    use rizz_media::stream::PAGE_FRAMES;
                    if rt.stream.is_none()
                        && let Some(counters) = &plan.stream
                    {
                        counters.unprepared(l.len());
                    }
                    let mut i = 0;
                    while i < l.len() {
                        let at = (src + i) % PAGE_FRAMES;
                        let n = (PAGE_FRAMES - at).min(l.len() - i);
                        let page = rt
                            .stream
                            .as_deref_mut()
                            .and_then(|s| s.page(*id, (src + i) / PAGE_FRAMES, n));
                        // A missing page is a zero source, not a skipped layer.
                        let channels = page.map_or((&[][..], &[][..]), |p| p.stereo());
                        write(
                            &mut l[i..i + n],
                            &mut r[i..i + n],
                            k + i as i64,
                            at,
                            channels,
                        );
                        i += n;
                    }
                }
                ClipSource::Synth(synth) => {
                    synth.render(src as i64, l);
                    for (i, (left, right)) in l.iter_mut().zip(r).enumerate() {
                        *left *= c.gain_at(k + i as i64);
                        *right = *left;
                    }
                }
            }
        });
    }
}

/// Runs one device chain in place (R-ENG-03, R-DSP-04, R-RT-03).
fn run_chain(
    infos: &[DeviceInfo],
    rts: &mut [DeviceRt],
    [l, r]: [&mut [f32]; 2],
    positions: &[i64],
    (time, map): (PluginTransport, &rizz_core::ConstantTempoMap),
    (history, mut modulation): (
        &crate::rt::PositionHistory,
        Option<&mut crate::modulators::Plan>,
    ),
    mut sources: Option<(&[TrackRt], &mut MasterRt)>,
) -> bool {
    let mut monitor = false;
    let n = l.len();
    for (info, d) in infos.iter().zip(rts.iter_mut()) {
        if let (Some(DeviceProc::Instrument(player)), Some(score)) = (&mut d.proc, &info.score) {
            let (a, b) = (&mut d.in_l[..n], &mut d.in_r[..n]);
            monitor |= player.play(score, positions, info.enabled, a, b, time);
            let bad = scrub(a, b);
            if bad > 0 {
                info.nonfinite.fetch_add(bad, Ordering::Relaxed);
            }
            if info.enabled {
                for (x, y) in l.iter_mut().zip(a) {
                    *x += *y;
                }
                for (x, y) in r.iter_mut().zip(b) {
                    *x += *y;
                }
            }
            continue;
        }
        if let Some(plan) = modulation.as_deref_mut()
            && let Some((_, delay)) = plan.delays.iter_mut().find(|(id, _)| *id == info.id)
        {
            delay.process(l, r);
        }
        // Advance both histories even while bypassed. The master's scratch
        // is free again as soon as this insert finishes its synchronous call.
        let key = match (&mut d.key, &mut sources) {
            (Some(edge), Some((done, scratch))) => {
                edge.main_delay.process(l, r);
                let input = read_input(&mut edge.input, edge.tap, done, scratch, n);
                if let Some(meter) = &info.key_peak {
                    meter.observe(input.0, input.1);
                }
                Some(input)
            }
            _ => None,
        };
        d.bypass.process(info.enabled, l, r, |l, r| {
            let controls = crate::modulators::inserts::Controls {
                scratch: &d.automation,
                plan: modulation.as_deref(),
            };
            match &mut d.proc {
                None | Some(DeviceProc::Instrument(_)) => {}
                Some(DeviceProc::Clocked(p)) => {
                    crate::automation::clocked(
                        p,
                        info,
                        controls,
                        [l, r],
                        history.clocked(info.arrival, positions, map.tempo()),
                        map,
                        key,
                    );
                }
                Some(DeviceProc::Builtin(p))
                    if !info.curves.is_empty() || !info.modulation.is_empty() =>
                {
                    crate::automation::builtin_timed(
                        p.as_mut(),
                        info,
                        controls,
                        l,
                        r,
                        (history.clocked(info.arrival, positions, map.tempo()), map),
                        key,
                    );
                }
                Some(DeviceProc::Builtin(p)) if key.is_some() => {
                    p.process_with_key(l, r, n, &info.params, key);
                }
                Some(DeviceProc::Builtin(p)) => p.process(l, r, n, &info.params),
                Some(DeviceProc::Plugin(p)) => {
                    d.in_l[..n].copy_from_slice(l);
                    d.in_r[..n].copy_from_slice(r);
                    let inputs: [&[f32]; 2] = [&d.in_l[..n], &d.in_r[..n]];
                    let mut outputs: [&mut [f32]; 2] = [&mut *l, &mut *r];
                    if info.curves.is_empty() {
                        p.process(&inputs, key, &mut outputs, n, &[], time);
                    } else {
                        crate::automation::plugin(
                            p,
                            &info.curves,
                            inputs,
                            key,
                            outputs,
                            history.delayed(info.arrival, positions),
                            time,
                        );
                    }
                }
            }
            let bad = scrub(l, r);
            if bad > 0 {
                info.nonfinite.fetch_add(bad, Ordering::Relaxed);
            }
        });
    }
    monitor
}

/// The master buffers are free until the final sum. Borrow the predecessor
/// directly on zero-delay edges, otherwise reuse that scratch for one read.
fn read_input<'a>(
    input: &mut Input,
    tap: crate::mix::v2::Tap,
    done: &'a [TrackRt],
    scratch: &'a mut MasterRt,
    n: usize,
) -> (&'a [f32], &'a [f32]) {
    let source = &done[input.source];
    let start = if tap == crate::mix::v2::Tap::PreFader {
        source.l.len() / 2
    } else {
        0
    };
    let (l, r) = (&source.l[start..start + n], &source.r[start..start + n]);
    if input.delay.is_empty() {
        return (l, r);
    }
    let (a, b) = (&mut scratch.l[..n], &mut scratch.r[..n]);
    a.copy_from_slice(l);
    b.copy_from_slice(r);
    input.delay.process(a, b);
    (a, b)
}

/// Optional track I/O borrowed for a single graph chunk.
pub(crate) enum TrackIo<'chunk, 'callback, 'buf> {
    Capture(
        &'chunk mut [(rizz_core::TrackId, &'buf mut [[f32; 2]])],
        usize,
    ),
    Monitor {
        index: usize,
        source: &'chunk mut (dyn crate::TrackMonitor + 'callback),
        stopped_at: i64,
    },
}

/// Processes `n` frames of every track and the master bus. `tgain` holds the
/// per-sample transport fade gain applied to the final mix. The master
/// output is left in `rt.master.l/r[..n]`. Returns whether live input was routed.
pub(crate) fn process_graph(
    plan: &RenderPlan,
    rt: &mut RtState,
    n: usize,
    tgain: &[f32],
    meters: &mut rtrb::Producer<MeterFrame>,
    time: PluginTransport,
    mut io: Option<TrackIo<'_, '_, '_>>,
) -> bool {
    let master = &mut rt.master;
    let mut monitor = false;
    let mut routed = false;
    let positions = rt.positions.get(..n).unwrap_or_default();
    // The schedule guarantees all incoming edges point into `done`.
    for (i, info) in plan.tracks.iter().enumerate() {
        let (done, rest) = rt.tracks.split_at_mut(i);
        let (current, later) = rest.split_at_mut(1);
        let t = &mut current[0];
        let mut rack = crate::modulators::inserts::rack_owner(info)
            .and_then(|owner| owner.checked_sub(i + 1))
            .and_then(|j| later.get_mut(j))
            .and_then(|parent| parent.modulation.as_deref_mut());
        let (l, r) = (&mut t.l[..n], &mut t.r[..n]);
        if let Some(plan) = rack.as_deref_mut() {
            crate::modulators::inserts::advance(plan, positions, &rt.history, done, true);
        }
        if let Some(modulation) = &mut t.modulation {
            crate::modulators::inserts::advance(modulation, positions, &rt.history, done, false);
        }
        if let (Some(state), Some(source)) = (&mut t.forge, &info.forge) {
            let node = &mut state.node;
            let before = node.invalid_samples();
            if let Some(plan) = t.modulation.as_deref() {
                let delay = source.input_delay;
                let clock = if delay == 0 {
                    positions
                } else {
                    let clock = &mut state.clock[..n];
                    for (dst, at) in clock.iter_mut().zip(rt.history.delayed(delay, positions)) {
                        *dst = *at;
                    }
                    &*clock
                };
                // Unprimed PDC frames aren't a transport stop. Keep the
                // initial voice state untouched until its first real sample.
                let skip = if delay > 0 && positions.first().is_some_and(|&p| p >= 0) {
                    clock.iter().take_while(|&&p| p < 0).count()
                } else {
                    0
                };
                l[..skip].fill(0.);
                r[..skip].fill(0.);
                node.render_with(
                    &clock[skip..],
                    &mut l[skip..],
                    &mut r[skip..],
                    &mut crate::modulators::inserts::GlobalInputs {
                        plan,
                        positions: clock.iter(),
                        delay,
                    },
                );
            } else {
                node.render(positions, l, r);
            }
            let mut invalid = node.invalid_samples().saturating_sub(before);
            if let Some(TrackIo::Monitor {
                index,
                source: live,
                stopped_at,
            }) = &mut io
                && *index == i
            {
                // Live input follows the transport, not the score's delayed clock.
                monitor |= live.mix(positions, *stopped_at, l, r);
                routed = true;
                invalid = invalid.saturating_add(scrub(l, r));
            }
            if invalid != 0 {
                source
                    .nonfinite
                    .fetch_add(invalid, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if !info.clips.is_empty() || info.forge.is_some() {
            t.clip_delay.process(l, r);
        }
        for (input, send) in t.inputs.iter_mut().zip(&info.sends) {
            let (a, b) = read_input(input, send.unwrap_or_default(), done, master, n);
            for (dest, src) in l.iter_mut().zip(a) {
                *dest += src * input.gain;
            }
            for (dest, src) in r.iter_mut().zip(b) {
                *dest += src * input.gain;
            }
        }
        monitor |= run_chain(
            &info.devices,
            &mut t.devices,
            [l, r],
            positions,
            (time, plan.time_map()),
            (&rt.history, rack.or(t.modulation.as_deref_mut())),
            Some((done, master)),
        );
        if let Some(channel) = &mut t.channel {
            let side = t
                .side
                .as_mut()
                .map(|input| read_input(input, info.side_tap, done, master, n));
            t.signal_delay.process(l, r);
            let positions = rt.history.delayed(info.departure, &rt.positions[..n]);
            channel.process(l, r, side, positions);
        }
        if info.pre {
            t.l.copy_within(..n, plan.config.max_block);
            t.r.copy_within(..n, plan.config.max_block);
        }
        mix_track(info, t, n, meters);
    }
    // Read the same post-fader planes as sends and keys. Final-mix PDC
    // below mutates these buffers in-place, so capture before that step.
    if let Some(TrackIo::Capture(taps, offset)) = io {
        for (id, buffer) in taps {
            if let Some(track) = plan.find_track(*id).and_then(|i| rt.tracks.get(i))
                && let Some(dst) = buffer.get_mut(offset..offset + n)
            {
                for (pair, (&l, &r)) in dst.iter_mut().zip(track.l.iter().zip(&track.r)) {
                    *pair = [l, r];
                }
            }
        }
    }
    master.l[..n].fill(0.0);
    master.r[..n].fill(0.0);
    for (info, t) in plan.tracks.iter().zip(&mut rt.tracks) {
        // Advance even a solo-hidden dry path: a later plan can reuse its delay.
        let (l, r) = (&mut t.l[..n], &mut t.r[..n]);
        t.pdc.process(l, r);
        if !info.to_master {
            continue;
        }
        for (m, s) in master.l[..n].iter_mut().zip(l.iter()) {
            *m += s;
        }
        for (m, s) in master.r[..n].iter_mut().zip(r.iter()) {
            *m += s;
        }
    }

    let (l, r) = (&mut master.l[..n], &mut master.r[..n]);
    run_chain(
        &plan.master.devices,
        &mut master.devices,
        [l, r],
        positions,
        (time, plan.time_map()),
        (&rt.history, None),
        None,
    );
    rt.history.record(positions, plan.time_map().tempo());
    master
        .vol
        .set_target(volume_to_linear(plan.master.mix.get(MIX_VOLUME_SLOT)));
    // One ramp after all storage (including master devices) covers both
    // dry and wet audio and silences the stopped suffix of a partial block.
    for (i, ((sl, sr), gain)) in l.iter_mut().zip(r.iter_mut()).zip(tgain).enumerate() {
        let stopped_monitor = monitor && positions.get(i) == Some(&-1);
        let v = master.vol.next_value() * if stopped_monitor { 1. } else { *gain };
        *sl *= v;
        *sr *= v;
        if let Some(m) = master.meter.push(*sl, *sr) {
            push_meter(meters, MeterTarget::Master, m);
        }
    }
    routed
}

/// Volume → audible (mute/solo) → pan or bus balance, smoothed per sample,
/// then the post-fader meter (R-ENG-03, R-DSP-05, R-DSP-06).
fn mix_track(
    info: &TrackInfo,
    t: &mut crate::plan::TrackRt,
    n: usize,
    meters: &mut rtrb::Producer<MeterFrame>,
) {
    t.vol
        .set_target(volume_to_linear(info.mix.get(MIX_VOLUME_SLOT)));
    t.pan.set_target(info.mix.get(MIX_PAN_SLOT));
    t.audible.set_target(if info.audible { 1.0 } else { 0.0 });
    let gains = |pan: f32| {
        if info.is_bus {
            // Bus inputs are already panned. A centered bus must pass both sides at unity.
            (1.0 - pan.max(0.0), 1.0 + pan.min(0.0))
        } else {
            pan_gains(pan)
        }
    };
    let mut cached = gains(t.pan.value());
    for i in 0..n {
        let g = t.vol.next_value() * t.audible.next_value();
        let (gl, gr) = if t.pan.is_ramping() {
            cached = gains(t.pan.next_value());
            cached
        } else {
            cached
        };
        let (l, r) = (t.l[i] * g * gl, t.r[i] * g * gr);
        t.l[i] = l;
        t.r[i] = r;
        if let Some(m) = t.meter.push(l, r) {
            push_meter(meters, MeterTarget::Track(info.id), m);
        }
    }
}

/// Moves running state from `old` into `new` (R-RT-02): device instances
/// matched by `DeviceId` + kind + configuration, bypass delays, track
/// smoothers, delay-compensation history and meters matched by `TrackId`.
/// Allocation-free; displaced fresh instances end up in `old` and are dropped
/// with it by the collector.
pub(crate) fn hand_over(
    old_plan: &RenderPlan,
    old: &mut RtState,
    new_plan: &RenderPlan,
    new: &mut RtState,
) {
    new.history
        .carry(&mut old.history, old_plan.time_map().tempo());
    for (ti, info) in new_plan.tracks.iter().enumerate() {
        let Some(oi) = old_plan.find_track(info.id) else {
            continue;
        };
        let (o, nt) = (&mut old.tracks[oi], &mut new.tracks[ti]);
        if let (Some(current), Some(previous)) = (&mut nt.modulation, &mut o.modulation) {
            current.transfer(previous);
        }
        nt.vol.continue_from(&o.vol);
        let old_info = &old_plan.tracks[oi];
        if let (Some(current), Some(previous), Some(new), Some(old)) =
            (&info.forge, &old_info.forge, &mut nt.forge, &mut o.forge)
            && current.id == previous.id
            && current.input_delay == previous.input_delay
        {
            new.node.transfer_from(&mut old.node);
        }
        if info.pre && old_info.pre && new_plan.config.max_block == old_plan.config.max_block {
            std::mem::swap(&mut nt.l, &mut o.l);
            std::mem::swap(&mut nt.r, &mut o.r);
        }
        nt.pan.continue_from(&o.pan);
        // A hidden reader-only source can have unity gain and pending dry
        // samples. Don't fade those into a newly connected but silent path.
        // Previously connected paths still carry their normal fade-out.
        if old_info.to_master || !info.to_master || info.audible {
            nt.audible.continue_from(&o.audible);
            nt.pdc.swap_if_same_len(&mut o.pdc);
        }
        nt.clip_delay.swap_if_same_len(&mut o.clip_delay);
        nt.signal_delay.swap_if_same_len(&mut o.signal_delay);
        if let (Some(new), Some(old)) = (&mut nt.channel, &mut o.channel) {
            new.carry(old);
        }
        if let (Some(new), Some(old)) = (&mut nt.side, &mut o.side)
            && info.side_tap == old_info.side_tap
            && new_plan.tracks[new.source].id == old_plan.tracks[old.source].id
        {
            new.delay.swap_if_same_len(&mut old.delay);
        }
        for (input, send) in nt.inputs.iter_mut().zip(&info.sends) {
            // Input lists are in predecessor order, not display order.
            if !input.delay.is_empty()
                && let Some(source) = old_plan.find_track(new_plan.tracks[input.source].id)
                && let Ok(i) = o.inputs.binary_search_by_key(&source, |edge| edge.source)
                && *send == old_info.sends[i]
            {
                input.delay.swap_if_same_len(&mut o.inputs[i].delay);
            }
        }
        nt.meter.swap_if_compatible(&mut o.meter);
    }
    new.master.vol.continue_from(&old.master.vol);
    new.master.meter.swap_if_compatible(&mut old.master.meter);
    carry_devices(old_plan, old, new_plan, new, true);
}

fn device_rt(state: &mut RtState, loc: DevLoc) -> &mut DeviceRt {
    match loc.track {
        Some(t) => &mut state.tracks[t].devices[loc.index],
        None => &mut state.master.devices[loc.index],
    }
}

fn compatible_owner(from: &RenderPlan, to: &RenderPlan, loc: DevLoc) -> Option<DevLoc> {
    let target = to.device_info(loc);
    if from.config.max_block != to.config.max_block {
        return None;
    }
    let old_loc = from.find_device(target.id)?;
    let source = from.device_info(old_loc);
    // Two unavailable inserts can still own compatible compensation delays.
    // Never let an unavailable predecessor supply a required processor.
    (source.has_instance == target.has_instance
        && source.sig == target.sig
        && source.crush_owner == target.crush_owner
        && source.latency == target.latency
        && source.descs == target.descs)
        .then_some(old_loc)
}

/// Every installed plan owns all its advertised instances. Check this before
/// moving anything out of the active graph: after a fault (or a caller using
/// the wrong predecessor) a pre-link may no longer have an owner.
pub(crate) fn can_install(
    plan: &RenderPlan,
    rt: &mut RtState,
    active: Option<&RenderPlan>,
) -> bool {
    plan.device_index.iter().all(|&(_, loc)| {
        !plan.device_info(loc).has_instance
            || device_rt(rt, loc).proc.is_some()
            || active.is_some_and(|old| compatible_owner(old, plan, loc).is_some())
    })
}

/// Skipped plans only supply pre-linked processors introduced since the last
/// audible plan. The audible graph has priority even across remove + undo.
/// All plans were rate-checked before claiming. No processor is dropped here.
pub(crate) fn carry_devices(
    old_plan: &RenderPlan,
    old: &mut RtState,
    new_plan: &RenderPlan,
    new: &mut RtState,
    audible: bool,
) {
    if old_plan.config.max_block != new_plan.config.max_block {
        return;
    }
    for &(_, loc) in &new_plan.device_index {
        let nd = device_rt(new, loc);
        if !audible && nd.proc.is_some() {
            continue;
        }
        let Some(oloc) = compatible_owner(old_plan, new_plan, loc) else {
            continue;
        };
        let od = device_rt(old, oloc);
        // Delays advance during bypass, but the detector does not. Reuse
        // pending input on re-enable without replaying stale filter memory.
        let reset_detector = match (&mut nd.key, &mut od.key) {
            (None, None) => false,
            (Some(key), Some(prev))
                if loc.track.map(|i| new_plan.tracks[i].id)
                    == oloc.track.map(|i| old_plan.tracks[i].id)
                    && new_plan.device_info(loc).arrival == old_plan.device_info(oloc).arrival
                    && key.main_delay.same_len(&prev.main_delay) =>
            {
                // A detector change must not drop program samples already
                // waiting at this insert, even when the insert is bypassed.
                let same_key = key.tap == prev.tap
                    && new_plan.tracks[key.input.source].id
                        == old_plan.tracks[prev.input.source].id
                    && key.input.delay.same_len(&prev.input.delay);
                if audible {
                    key.main_delay.swap_if_same_len(&mut prev.main_delay);
                    if same_key {
                        key.input.delay.swap_if_same_len(&mut prev.input.delay);
                    }
                }
                !same_key
                    || (new_plan.device_info(loc).enabled && !old_plan.device_info(oloc).enabled)
            }
            _ => true,
        };
        if od.proc.is_some() {
            std::mem::swap(&mut od.proc, &mut nd.proc);
            std::mem::swap(&mut od.bypass, &mut nd.bypass);
            if audible
                && reset_detector
                && let Some(p) = &mut nd.proc
            {
                p.reset();
            }
        }
    }
}
