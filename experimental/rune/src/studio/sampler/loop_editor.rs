//! Preview-only pad loops. Handles are native, pad-relative frames in playback
//! order. The verified worker bank is on the engine clock and starts at zero.
use super::{PadDrag, Palette, Source, Studio, selected_region, stop, wave};
use anyhow::{Context, Result, ensure};
use rizz_media::DecodedBuffer;
use rizzdaw_rune::controller::SamplerPlayback;
use rune::{El, Phase, Shape, Tx, canvas, el};
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

const MIN: usize = 16;
const ROOT: u8 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    start: usize,
    end: usize,
    fade: usize,
}

#[derive(Clone, Copy)]
enum Handle {
    In,
    Out,
    Fade,
}

impl Region {
    fn limits(self, handle: Handle, frames: usize) -> (usize, usize, usize) {
        match handle {
            Handle::In => (self.start, 0, self.end - MIN),
            Handle::Out => (self.end, self.start + MIN, frames),
            Handle::Fade => (self.fade, 0, (self.end - self.start) / 2),
        }
    }

    fn moved(mut self, handle: Handle, frames: usize, target: usize) -> Self {
        let (_, lo, hi) = self.limits(handle, frames);
        let value = target.clamp(lo, hi);
        match handle {
            Handle::In => self.start = value,
            Handle::Out => self.end = value,
            Handle::Fade => self.fade = value,
        }
        self.fade = self.fade.min((self.end - self.start) / 2);
        self
    }
}

#[derive(Clone)]
struct Binding {
    pad: PadDrag,
    ticks: Option<(i64, i64)>,
    audio: Weak<DecodedBuffer>,
    rate: u32,
}

fn ticks(s: &Studio) -> Option<(i64, i64)> {
    crate::timeline_tools::selection(s).map(|r| (r.start, r.end))
}

impl Binding {
    fn frames(&self) -> usize {
        self.pad.cuts[self.pad.pad + 1] - self.pad.cuts[self.pad.pad]
    }

    fn current(&self, s: &Studio) -> bool {
        let p = self.pad;
        s.sampler.pad == p.pad
            && s.session_id == p.session
            && s.song.ctl.document_revision() == p.revision
            && s.song.ctl.render_rate() == self.rate
            && ticks(s) == self.ticks
            && s.prompt.is_none()
            && !s.lost
            && crate::timeline_tools::sampler_visible(s)
            && s.sampler.boundaries(p.source) == p.cuts
            && PadDrag::capture(s, p.source, p.pad).shape == p.shape
            && selected_region(s).is_ok_and(|(source, audio)| {
                source == p.source && self.audio.as_ptr() == Arc::as_ptr(&audio)
            })
    }

    fn region(&self, editor: &Editor) -> Region {
        let p = self.pad;
        editor.drafts[p.pad]
            .as_ref()
            .filter(|(old, _)| {
                old.pad.session == p.session
                    && old.pad.source == p.source
                    && old.pad.cuts[p.pad..=p.pad + 1] == p.cuts[p.pad..=p.pad + 1]
                    && old.pad.shape.4 == p.shape.4
                    && old.audio.ptr_eq(&self.audio)
            })
            .map_or(
                Region {
                    start: 0,
                    end: self.frames(),
                    fade: 0,
                },
                |(_, r)| *r,
            )
    }

    fn edit(&self, s: &mut Studio, region: Region) {
        if self.current(s) && s.sampler.loops.open {
            stop(s);
            s.sampler.loops.drafts[self.pad.pad] = Some((self.clone(), region));
        }
    }
}

struct Gesture {
    binding: Binding,
    before: Region,
    handle: Handle,
    relative: bool,
    width: f32,
}

struct Request {
    binding: Binding,
    region: Region,
    key: u8,
    ready: bool,
}

struct Job {
    receive: mpsc::Receiver<Result<DecodedBuffer>>,
    discarded: bool,
}

#[derive(Default)]
pub(super) struct Editor {
    open: bool,
    drafts: Box<[Option<(Binding, Region)>; 16]>,
    gesture: Option<Gesture>,
    request: Option<Request>,
    job: Option<Job>,
}

impl Editor {
    // Keep even a cancelled worker in the slot until it replies. A burst of
    // notes can retain just one running job and the latest lightweight intent.
    pub(super) fn cancel(&mut self) {
        self.request = None;
        if let Some(g) = self.gesture.take() {
            self.drafts[g.binding.pad.pad] = Some((g.binding.clone(), g.before));
        }
        if let Some(job) = &mut self.job {
            job.discarded = true;
        }
    }
}

fn audition(s: &mut Studio, binding: &Binding, key: u8) {
    if !binding.current(s) || !s.sampler.loops.open {
        return;
    }
    stop(s);
    if !crate::preview_allowed(s) && !cfg!(test) {
        s.notice = "Loop preview needs audio output".into();
        return;
    }
    s.sampler.preview = Some(binding.pad.source);
    s.sampler.loops.request = Some(Request {
        binding: binding.clone(),
        region: binding.region(&s.sampler.loops),
        key,
        ready: false,
    });
}

// Called only AFTER commit_preview's transport, headless and selection vetoes.
// Some short-circuits its normal output path while waiting or after a failure.
pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> Option<bool> {
    let request = s.sampler.loops.request.as_ref()?;
    if !s.sampler.loops.open
        || !request.binding.current(s)
        || request.binding.region(&s.sampler.loops) != request.region
    {
        stop(s);
        return Some(true);
    }
    if request.ready {
        return None;
    }
    match advance(&s.song.ctl, &mut s.sampler.loops) {
        Ok(None) => {
            tx.wake_after(Duration::from_millis(12));
            Some(false)
        }
        Ok(Some(audio)) => {
            s.sampler.pending = Some(Arc::new(audio));
            None
        }
        Err(e) => {
            stop(s);
            s.notice = format!("Loop preview unavailable: {e}");
            Some(true)
        }
    }
}

fn advance(
    ctl: &rizzdaw_rune::controller::DocumentController,
    editor: &mut Editor,
) -> Result<Option<DecodedBuffer>> {
    let request = editor.request.as_mut().context("No pad selected")?;
    if let Some(job) = &editor.job {
        let reply = job.receive.try_recv();
        if matches!(reply, Err(mpsc::TryRecvError::Empty)) {
            return Ok(None);
        }
        let discarded = job.discarded;
        editor.job = None;
        if !discarded {
            let audio = reply.context("Preview worker stopped")??;
            request.ready = true;
            return Ok(Some(audio));
        }
    }
    let binding = &request.binding;
    let pad = binding.pad;
    let rate = binding.rate;
    let pcm = ctl.sampler_pcm_job(pad.source.clip, binding.ticks.map(|(a, b)| a..b))?;
    let (region, key) = (request.region, request.key);
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("sampler-loop".into())
        .spawn(move || {
            let result = pcm().and_then(|bank| render(bank, rate, pad, region, key));
            let _ = send.send(result);
        })?;
    editor.job = Some(Job {
        receive,
        discarded: false,
    });
    Ok(None)
}

fn render(
    mut bank: Vec<[f32; 2]>,
    rate: u32,
    pad: PadDrag,
    region: Region,
    key: u8,
) -> Result<DecodedBuffer> {
    ensure!(
        (8_000..=192_000).contains(&rate),
        "Choose an 8–192 kHz output"
    );
    let (pitch, attack, decay, gain, reverse) = pad.shape;
    // Project absolute native boundaries independently onto the actual verified
    // selection. Never scale a rounded width or read a neighbouring pad.
    let (lo, hi) = (pad.cuts[pad.pad], pad.cuts[pad.pad + 1]);
    ensure!(
        lo < hi && hi <= pad.source.frames && region.end <= hi - lo && region.start < region.end,
        "Check the loop and pad boundaries"
    );
    let project = |x: usize| {
        ((x as u64 * bank.len() as u64 + pad.source.frames as u64 / 2) / pad.source.frames as u64)
            as usize
    };
    let slice = project(lo)..project(hi);
    let edge = |x| {
        if reverse {
            slice.end - project(hi - x)
        } else {
            project(lo + x) - slice.start
        }
    };
    let sustain = edge(region.start)..edge(region.end);
    let fade = project(region.fade).min(sustain.len() / 2);
    let pcm = &mut bank[slice];
    if reverse {
        pcm.reverse();
    }
    let mut voice = SamplerPlayback::new(
        pcm,
        0..pcm.len(),
        ROOT,
        key,
        f32::from(pitch),
        Some(sustain),
        fade,
    )
    .map_err(anyhow::Error::msg)?;
    // Hold for at most four seconds; apply the pad envelope once, not per wrap.
    let ms = rate as f32 / 1000.;
    let attack = f32::from(attack) * ms;
    let decay = f32::from(decay) * ms;
    let frames = if decay > 0. {
        (attack + decay).round() as usize
    } else {
        4 * rate as usize
    };
    let ramp = (frames / 3).min((2. * ms) as usize).max(1);
    let gain = 10_f32.powf(f32::from(gain) / 20.);
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        let frame = voice.next_frame(pcm).context("Invalid loop audio")?;
        let env = if (i as f32) < attack {
            i as f32 / attack
        } else if decay > 0. {
            1. - (i as f32 - attack) / decay
        } else {
            1.
        };
        let level = gain * env * i.min(frames - 1 - i).min(ramp) as f32 / ramp as f32;
        let [l, r] = frame.map(|v| (v * level).clamp(-1., 1.));
        left.push(l);
        right.push(r);
    }
    DecodedBuffer::new(vec![left, right], rate).context("Invalid preview buffer")
}

// Drag against the down binding, even if Rune delivers Move to a rebuilt view.
fn drag(s: &mut Studio, binding: &Binding, handle: Option<Handle>, d: &rune::Drag) {
    if d.phase == Phase::Down {
        if !s.sampler.loops.open || !binding.current(s) || d.w <= 0. {
            return;
        }
        let before = binding.region(&s.sampler.loops);
        let relative = handle.is_none();
        let handle = handle.unwrap_or_else(|| {
            let mid = (before.start + before.end) as f32 * 0.5 / binding.frames() as f32;
            if d.x / d.w < mid {
                Handle::In
            } else {
                Handle::Out
            }
        });
        stop(s);
        s.sampler.loops.gesture = Some(Gesture {
            binding: binding.clone(),
            before,
            handle,
            relative,
            width: d.w,
        });
        if relative {
            return;
        }
    }
    let Some(g) = s.sampler.loops.gesture.take() else {
        return;
    };
    if !g.binding.current(s) || !s.sampler.loops.open {
        s.sampler.loops.drafts[g.binding.pad.pad] = Some((g.binding.clone(), g.before));
        return;
    }
    let frames = g.binding.frames();
    let (origin, min, max) = g.before.limits(g.handle, frames);
    let target = if g.relative {
        origin as f64 + f64::from((d.x - d.start_x) / g.width) * frames as f64
    } else {
        min as f64 + f64::from((d.x / g.width).clamp(0., 1.)) * (max - min) as f64
    };
    let region = if d.cancelled() {
        g.before
    } else {
        g.before.moved(g.handle, frames, target.round() as usize)
    };
    s.sampler.loops.drafts[g.binding.pad.pad] = Some((g.binding.clone(), region));
    if !d.cancelled() && d.phase != Phase::Up {
        s.sampler.loops.gesture = Some(g);
    }
}

fn slider(p: &Palette, binding: &Binding, region: Region, handle: Handle, w: f32) -> El {
    let u = p.scale;
    let (key, title) = match handle {
        Handle::In => ("loop-in", "In"),
        Handle::Out => ("loop-out", "Out"),
        Handle::Fade => ("loop-fade", "Xfade"),
    };
    let frames = binding.frames();
    let (v, lo, hi) = region.limits(handle, frames);
    let label = format!("{title} {v}");
    let b = binding.clone();
    let set = move |s: &mut Studio, target: usize| {
        if b.region(&s.sampler.loops) == region {
            b.edit(s, region.moved(handle, frames, target));
        }
    };
    let step = set.clone();
    let limit = set.clone();
    let b = binding.clone();
    let ratio = (v - lo) as f32 / (hi - lo).max(1) as f32;
    let help = "Drag or use arrows for single frames. Home/End set limits. Crossfade is per side.";
    el().key(key)
        .size(w, 28. * u)
        .role("slider")
        .focusable(true)
        .focus_ring(2., 1., p.accent)
        .label(format!("Loop {title} in native frames: {v}"))
        .help(help)
        .range_value(v as f64, lo as f64, hi as f64)
        .range_step(1.)
        .child(
            p.label(label, 12., 650., p.ink)
                .w(w)
                .truncate()
                .absolute(0., u),
        )
        .child(el().size(w, 3. * u).fill(p.grid).absolute(0., 21. * u))
        .child(
            el().size(w * ratio, 3. * u)
                .fill(p.accent)
                .absolute(0., 21. * u),
        )
        .child(
            el().size(5. * u, 9. * u)
                .fill(p.ink)
                .absolute((w - 5. * u) * ratio, 18. * u),
        )
        .on_step(move |s: &mut Studio, d, _| step(s, v.saturating_add_signed(d as isize)))
        .on_step_limit(move |s: &mut Studio, end, _| limit(s, if end { hi } else { lo }))
        .on_set_value(move |s: &mut Studio, n, _| set(s, n.round() as usize))
        .on_drag(move |s: &mut Studio, d, tx| {
            drag(s, &b, Some(handle), d);
            tx.instant();
        })
}

fn strip(
    p: &Palette,
    binding: Binding,
    audio: &DecodedBuffer,
    region: Region,
    w: f32,
    h: f32,
) -> El {
    let u = p.scale;
    let frames = binding.frames();
    let pad = binding.pad;
    let offset = pad.source.offset + pad.cuts[pad.pad];
    let x = |i| w * i as f32 / frames as f32;
    let (a, b, f) = (x(region.start), x(region.end), x(region.fade));
    let mut shape = Shape::new()
        .rect([0., 0., w, h], p.bg)
        .rect([a, 0., b - a, h], p.bg.mix(p.accent, 0.16));
    // Small, bounded overview of the selected slice in playback order.
    let cols = frames.min(512).min(w.ceil() as usize);
    let left = audio.channel(0);
    let right = audio.channel(usize::from(audio.num_channels() > 1));
    for i in 0..cols {
        let lo = i * frames / cols;
        let hi = (i + 1) * frames / cols;
        let peak = (lo..hi)
            .step_by((hi - lo).div_ceil(16))
            .map(|j| {
                let at = offset + if pad.shape.4 { frames - 1 - j } else { j };
                left[at].abs().max(right[at].abs())
            })
            .fold(0., f32::max)
            .clamp(0.02, 1.);
        shape = shape.rect(
            [x(lo), h * 0.5 * (1. - peak), x(hi) - x(lo), h * peak],
            p.dim,
        );
    }
    for (edge, from, y) in [(a, a, 0.), (b, b - f, h - 5. * u)] {
        if f > 0. {
            shape = shape.rect([from, 0., f, h], p.accent.alpha(0.35));
        }
        shape = shape
            .rect([(edge - u).clamp(0., w - 2. * u), 0., 2. * u, h], p.accent)
            .rect(
                [(edge - 6. * u).clamp(0., w - 12. * u), y, 12. * u, 5. * u],
                p.ink,
            );
    }
    let label = format!(
        "Pad {} · loop {} to {} · crossfade {} frames per side",
        pad.pad + 1,
        region.start,
        region.end,
        region.fade
    );
    el().key("loop-strip")
        .size(w, h)
        .label(label)
        .help("Drag the nearest handle. Escape cancels. Shaded edges crossfade.")
        .child(canvas(shape.view_box(w, h)).size(w, h))
        .on_drag(move |s: &mut Studio, d, tx| {
            drag(s, &binding, None, d);
            tx.instant();
        })
}

/// Drop-in replacement for wave::view in the Arrange strip. Preserve the cut
/// tools in small docks; no preview editing or PCM work without an explicit opt-in.
pub(super) fn view(
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &Arc<DecodedBuffer>,
    w: f32,
    h: f32,
) -> El {
    let u = p.scale;
    if w < 480. * u || h < 96. * u {
        return wave::view(s, p, source, audio, w, h);
    }
    let editor = &s.sampler.loops;
    let open = editor.open;
    let binding = Binding {
        pad: PadDrag::capture(s, source, s.sampler.pad),
        ticks: ticks(s),
        audio: Arc::downgrade(audio),
        rate: s.song.ctl.render_rate(),
    };
    let b = binding.clone();
    let mut panel = el().size(w, h).child(
        p.control(
            "inline-sampler-loop",
            if open { "Back to cuts" } else { "Loop pad" },
            94.,
            open,
            move |s| {
                if b.current(s) && s.sampler.loops.open == open {
                    stop(s);
                    s.sampler.loops.open = !open;
                }
            },
        )
        .help(
            "Edit and hear a pad loop. Preview only; Place pad still prints the original one-shot.",
        )
        .press_on_return(),
    );
    let x = 104. * u;
    if !open {
        return panel.child(wave::view(s, p, source, audio, w - x, h).absolute(x, 0.));
    }
    if binding.frames() < MIN {
        return panel.child(
            p.label(
                "Widen this pad to at least 16 frames to loop it.",
                12.,
                600.,
                p.dim,
            )
            .w(w - x)
            .truncate()
            .absolute(x, 6. * u),
        );
    }
    let region = binding.region(editor);
    let pitch = (w - x + 10. * u) / 3.;
    for (i, handle) in [Handle::In, Handle::Out, Handle::Fade]
        .into_iter()
        .enumerate()
    {
        panel = panel.child(
            slider(p, &binding, region, handle, pitch - 10. * u).absolute(x + i as f32 * pitch, 0.),
        );
    }
    let row = h - 28. * u;
    panel = panel
        .child(strip(p, binding.clone(), audio, region, w, row - 36. * u).absolute(0., 32. * u))
        .child(
            p.label("Preview only", 11., 650., p.dim)
                .absolute(0., row + 6. * u),
        );
    let x = 76. * u;
    let pitch = (w - x + 3. * u) / 13.;
    for key in ROOT..=ROOT + 12 {
        let name = crate::browser_forge::note_name(key);
        let b = binding.clone();
        let active = editor.request.as_ref().is_some_and(|r| r.key == key);
        panel = panel.child(
            p.control(
                &format!("loop-key-{key}"),
                &name,
                pitch / u - 3.,
                active,
                move |s| audition(s, &b, key),
            )
            .label(format!("Preview pad {} at {name}", s.sampler.pad + 1))
            .help("Hear up to 4 seconds of the loop. C4 is the pad pitch. Stop pad cancels.")
            .press_on_return()
            .absolute(x + f32::from(key - ROOT) * pitch, row),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    #[test]
    fn edges_never_cross_and_shrinking_the_loop_limits_both_fade_sides() {
        let region = Region {
            start: 10,
            end: 91,
            fade: 0,
        }
        .moved(Handle::Fade, 100, usize::MAX);
        assert_eq!(region.fade, 40);
        assert_eq!(
            region.moved(Handle::In, 100, 100),
            Region {
                start: 75,
                end: 91,
                fade: 8
            }
        );
        assert_eq!(
            region.moved(Handle::Out, 100, 0),
            Region {
                start: 10,
                end: 26,
                fade: 8
            }
        );
    }

    #[test]
    fn engine_clock_octave_and_seam_stay_inside_the_selected_pad() -> Result<()> {
        let source = Source {
            clip: rizz_core::ClipId::new(),
            media: rizz_core::MediaId::new(),
            offset: 912,
            frames: 512,
        };
        let mut pad = PadDrag {
            session: rizz_core::ProjectId::new(),
            revision: 0,
            source,
            pad: 3,
            cuts: source.even(),
            shape: (0, 0, 0, 0, false),
        };
        // 32 native frames per slice, 64 engine frames. Neighbours are poison.
        let mut pcm = vec![[f32::NAN; 2]; 1024];
        for (i, pair) in pcm[192..256].iter_mut().enumerate() {
            *pair = [i as f32 / 64., -(i as f32) / 128.];
        }
        let region = Region {
            start: 8,
            end: 24,
            fade: 0,
        };
        let high = render(pcm.clone(), 8_000, pad, region, 72)?;
        assert_eq!(high.frames(), 32_000);
        assert_eq!(high.channel(0)[23], 46. / 64.);
        assert_eq!(high.channel(0)[24], 16. / 64.);
        assert_eq!(high.channel(1)[25], -18. / 128.);
        let root = render(pcm.clone(), 8_000, pad, Region { fade: 2, ..region }, 60)?;
        assert_eq!(root.channel(0)[47], 31.5 / 64.);
        assert_eq!(root.channel(0)[48], 31.5 / 64.);
        assert_eq!(root.channel(0)[31_999], 0.);
        pad.shape.4 = true;
        assert_eq!(
            render(pcm, 8_000, pad, region, 60)?.channel(0)[48],
            47. / 64.
        );
        assert!(render(vec![[0.; 2]; 256], 8_000, pad, region, 60).is_err());
        Ok(())
    }

    #[test]
    fn drag_cancel_retrigger_and_gate_never_publish_a_stale_buffer() -> Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let mut state = Studio::new(crate::Score::load(&path, true)?);
        let (t, c) = state
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .find_map(|(t, track)| {
                track
                    .clips()
                    .iter()
                    .position(|c| {
                        state
                            .song
                            .ctl
                            .sampler_region(c.id())
                            .is_ok_and(|(_, r)| r.len() >= 1024)
                    })
                    .map(|c| (t, c))
            })
            .expect("playable clip");
        state.select_clip(t, c);
        crate::timeline_tools::show(&mut state, crate::timeline_tools::Tool::Sampler);
        let before = state.song.doc().clone();
        let mut rt = Runtime::new(
            state,
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 960., 640., 1.);
                super::super::inline_view(s, &p, 960., 280.)
            },
            (960., 280.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("inline-sampler-loop");
        rt.frame(0.016);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("loop-strip"))
            .unwrap()
            .rect;
        rt.pointer_down(x + 1., y + h / 2.);
        rt.pointer_move(x + w / 3., y + h / 2.);
        rt.frame(0.016);
        assert!(rt.state.sampler.loops.drafts[0].as_ref().unwrap().1.start > 0);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(
            rt.state.sampler.loops.drafts[0].as_ref().unwrap().1.start,
            0
        );
        rt.click("loop-key-60");
        rt.frame(0.016);
        let (send, receive) = mpsc::sync_channel(1);
        rt.state.sampler.loops.job = Some(Job {
            receive,
            discarded: false,
        });
        for key in ["loop-key-62", "loop-key-60"] {
            rt.click(key);
            rt.frame(0.016);
            assert_eq!(poll(&mut rt.state, &mut Tx::default()), Some(false));
        }
        assert!(rt.state.sampler.loops.job.as_ref().unwrap().discarded);
        send.send(Ok(DecodedBuffer::new(vec![vec![0.; 16]], 48_000).unwrap()))
            .unwrap();
        rt.state.sampler.pad = 1;
        assert_eq!(poll(&mut rt.state, &mut Tx::default()), Some(true));
        assert!(rt.state.sampler.pending.is_none());
        rt.frame(0.016);
        rt.click("loop-key-72");
        assert!(super::super::commit_preview(
            &mut rt.state,
            &mut Tx::default(),
            false
        ));
        assert!(rt.state.sampler.loops.request.is_none());
        assert!(rt.state.sampler.preview.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
