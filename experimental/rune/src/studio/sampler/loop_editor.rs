//! Preview-only pad loops. Handles are native, pad-relative frames in playback
//! order. The verified worker bank is on the engine clock and starts at zero.
use super::{
    PadDrag, Palette, Source, Studio, frame_count, native_time, selected_region, stop, wave,
};
use anyhow::{Context, Result, ensure};
use rizz_media::DecodedBuffer;
use rizz_persist::paths::{MediaLocation, resolve_verified_media};
use rizzdaw_rune::controller::{DocumentController, SamplerPlayback};
use rune::{El, Phase, Shape, Tx, canvas, el};
use std::ops::Range;
use std::path::PathBuf;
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
    document: Weak<rizz_core::Document>,
    path: PathBuf,
    region: Region,
    key: u8,
    stage: Stage,
}

enum Stage {
    Render,
    Verify,
    Ready,
}

struct Job {
    receive: mpsc::Receiver<Result<DecodedBuffer>>,
    discarded: bool,
}

impl Job {
    fn spawn(work: impl FnOnce() -> Result<DecodedBuffer> + Send + 'static) -> Result<Self> {
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("sampler-loop".into())
            .spawn(move || {
                let _ = send.send(work());
            })?;
        Ok(Self {
            receive,
            discarded: false,
        })
    }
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
    pub(super) fn dragging(&self) -> bool {
        self.gesture.is_some()
    }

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
        document: Arc::downgrade(s.song.doc()),
        path: s.song.ctl.source().to_owned(),
        region: binding.region(&s.sampler.loops),
        key,
        stage: Stage::Render,
    });
}

// Called only AFTER commit_preview's transport, headless and selection vetoes.
// Some short-circuits its normal output path while waiting or after a failure.
pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> Option<bool> {
    let request = s.sampler.loops.request.as_ref()?;
    if !s.sampler.loops.open
        || s.sampler.preview != Some(request.binding.pad.source)
        || !request.document.ptr_eq(&Arc::downgrade(s.song.doc()))
        || request.path != s.song.ctl.source()
        || !request.binding.current(s)
        || request.binding.region(&s.sampler.loops) != request.region
    {
        stop(s);
        return Some(true);
    }
    if matches!(request.stage, Stage::Ready) {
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

fn advance(ctl: &DocumentController, editor: &mut Editor) -> Result<Option<DecodedBuffer>> {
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
            ensure!(
                audio.sample_rate() == request.binding.rate && audio.num_channels() == 2,
                "Loop preview output changed"
            );
            if matches!(request.stage, Stage::Render) {
                // The verified capture may have waited in the queue while the
                // file changed. Recheck its digest off the UI thread before
                // handing it to output. Cancellation discards either stage.
                let media = ctl
                    .project()
                    .media()
                    .get(&request.binding.pad.source.media)
                    .context("Loop source removed")?
                    .clone();
                let path = request.path.clone();
                editor.job = Some(Job::spawn(move || {
                    ensure!(
                        !matches!(
                            resolve_verified_media(&media, Some(&path))?,
                            MediaLocation::Missing
                        ),
                        "Loop source missing"
                    );
                    Ok(audio)
                })?);
                request.stage = Stage::Verify;
                return Ok(None);
            }
            request.stage = Stage::Ready;
            return Ok(Some(audio));
        }
    }
    let binding = &request.binding;
    let pad = binding.pad;
    let ticks = binding.ticks.map(|(a, b)| a..b);
    let projected = project(ctl, pad, ticks.clone(), request.region)?;
    let pcm = ctl.sampler_pcm_job(pad.source.clip, ticks)?;
    let key = request.key;
    editor.job = Some(Job::spawn(move || render(pcm()?, projected, key))?);
    Ok(None)
}

struct Projected {
    pad: PadDrag,
    rate: u32,
    frames: usize,
    slice: Range<usize>,
    sustain: Range<usize>,
    fade: usize,
}

fn project(
    ctl: &DocumentController,
    pad: PadDrag,
    ticks: Option<Range<i64>>,
    region: Region,
) -> Result<Projected> {
    let mut draft = ctl.sampler_bank_draft(pad.source.clip, ticks)?;
    let source = draft.source();
    ensure!(
        source.media == pad.source.media
            && source.region.start == pad.source.offset
            && source.region.len() == pad.source.frames,
        "Loop source or selection changed"
    );
    let native_rate = u64::from(source.native_rate);
    ensure!(pad.pad < 16, "Choose a pad");
    let (lo, hi) = (pad.cuts[pad.pad], pad.cuts[pad.pad + 1]);
    ensure!(
        lo < hi
            && hi <= pad.source.frames
            && region.end <= hi - lo
            && region.end.saturating_sub(region.start) >= MIN
            && region.fade <= (region.end - region.start) / 2,
        "Check the loop and pad boundaries"
    );
    // Use the bank's absolute source clock and actual resident window for
    // both intervals. Other pads may be too narrow to audition independently.
    let mut interval = |range: Range<usize>| -> Result<_> {
        let mut cuts = std::array::from_fn(|_| None);
        cuts[pad.pad] = Some(pad.source.offset + range.start..pad.source.offset + range.end);
        draft.recut(cuts, [0; 16], &[])?;
        let (window, mut ranges) = draft.project(ctl)?;
        Ok((window, ranges[pad.pad].take().context("Missing loop pad")?))
    };
    let (window, slice) = interval(lo..hi)?;
    let reverse = pad.shape.4;
    let bounds = if reverse {
        hi - region.end..hi - region.start
    } else {
        lo + region.start..lo + region.end
    };
    let (current, span) = if bounds == (lo..hi) {
        (window.clone(), slice.clone())
    } else {
        interval(bounds.clone())?
    };
    ensure!(
        current == window
            && slice.start <= span.start
            && span.end <= slice.end
            && (bounds.start == lo || span.start > slice.start)
            && (bounds.end == hi || span.end < slice.end),
        "Loop edge collapsed at the output rate"
    );
    let sustain = if reverse {
        slice.end - span.end..slice.end - span.start
    } else {
        span.start - slice.start..span.end - slice.start
    };
    // Both sides share a single crossfade duration.
    let fade = (region.fade as u64 * u64::from(ctl.render_rate()) + native_rate / 2) / native_rate;
    Ok(Projected {
        pad,
        rate: ctl.render_rate(),
        frames: window.len(),
        slice,
        fade: (fade as usize).min(sustain.len() / 2),
        sustain,
    })
}

fn render(mut bank: Vec<[f32; 2]>, projected: Projected, key: u8) -> Result<DecodedBuffer> {
    let rate = projected.rate;
    ensure!(
        (8_000..=192_000).contains(&rate),
        "Choose an 8–192 kHz output"
    );
    ensure!(bank.len() == projected.frames, "Loop PCM window changed");
    let (pitch, attack, decay, gain, reverse) = projected.pad.shape;
    let pcm = bank.get_mut(projected.slice).context("Invalid loop pad")?;
    if reverse {
        pcm.reverse();
    }
    let mut voice = SamplerPlayback::new(
        pcm,
        0..pcm.len(),
        ROOT,
        key,
        f32::from(pitch),
        Some(projected.sustain),
        projected.fade,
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

fn slider(
    p: &Palette,
    binding: &Binding,
    region: Region,
    handle: Handle,
    w: f32,
    native_rate: u32,
) -> El {
    let u = p.scale;
    let (key, title) = match handle {
        Handle::In => ("loop-in", "In"),
        Handle::Out => ("loop-out", "Out"),
        Handle::Fade => ("loop-fade", "Xfade"),
    };
    let frames = binding.frames();
    let (v, lo, hi) = region.limits(handle, frames);
    // Binding::rate is the output clock. These values are still in native
    // frame coordinates, before projection, pitch and keyboard transposition.
    let time = native_time(v, native_rate);
    let count = frame_count(v);
    let origin = if matches!(handle, Handle::Fade) {
        "per side"
    } else {
        "from pad start"
    };
    let label = if w >= 260. * u && matches!(handle, Handle::Fade) {
        format!("{title} {time} · {count} per side")
    } else if w >= 216. * u {
        format!("{title} {time} · {count}")
    } else {
        format!("{title} {time}")
    };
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
    let detail = format!("Loop {title}: {time} {origin} · {count} at {native_rate} Hz");
    el().key(key)
        .size(w, 28. * u)
        .role("slider")
        .focusable(true)
        .focus_ring(2., 1., p.accent)
        .label(detail.clone())
        .help(format!(
            "{detail}, before tuning. Drag or use arrows for single frames. Home/End set limits."
        ))
        .range_value(v as f64, lo as f64, hi as f64)
        .range_step(1.)
        .child(
            p.label(label, 12., 650., p.ink)
                .key(format!("{key}-time"))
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
        "Pad {} · loop from frame {} to frame {} · crossfade {} per side · {} Hz",
        pad.pad + 1,
        region.start,
        region.end,
        frame_count(region.fade),
        audio.sample_rate()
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
        return wave::view(s, p, source, audio, w, h, 0.);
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
    let toggle = p
        .control(
            "inline-sampler-loop",
            if open { "Back to cuts" } else { "Loop pad" },
            94.,
            open,
            move |s| {
                if b.current(s) && s.sampler.loops.open == open && !wave::edits::busy(s) {
                    stop(s);
                    s.sampler.loops.open = !open;
                }
            },
        )
        .disabled(wave::edits::busy(s))
        .help(
            "Edit and hear a pad loop. Preview only; Place pad still prints the original one-shot.",
        )
        .press_on_return();
    let x = 104. * u;
    if !open || s.sampler.wave.reviewing(s) {
        return wave::view(s, p, source, audio, w, h, x).child(toggle.absolute(0., 0.));
    }
    let mut panel = el().size(w, h).child(toggle);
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
            slider(
                p,
                &binding,
                region,
                handle,
                pitch - 10. * u,
                audio.sample_rate(),
            )
            .absolute(x + i as f32 * pitch, 0.),
        );
    }
    let row = h - 28. * u;
    let (caption, inset) = if w >= 760. * u {
        (
            format!(
                "Pad {:02} · loop preview only · C4 = base",
                s.sampler.pad + 1
            ),
            214.,
        )
    } else {
        ("Preview only".into(), 76.)
    };
    let x = inset * u;
    panel = panel
        .child(strip(p, binding.clone(), audio, region, w, row - 36. * u).absolute(0., 32. * u))
        .child(
            p.label(caption, 11., 650., p.dim)
                .key("sampler-loop-preview")
                .w(x - 4. * u)
                .truncate()
                .help("These keys transpose one slice. Loop edits affect preview only; Place prints a one-shot.")
                .absolute(0., row + 6. * u),
        );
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
        let projected = |pad, fade| Projected {
            pad,
            rate: 8_000,
            frames: 1024,
            slice: 192..256,
            sustain: 16..48,
            fade,
        };
        let high = render(pcm.clone(), projected(pad, 0), 72)?;
        assert_eq!(high.frames(), 32_000);
        assert_eq!(high.channel(0)[23], 46. / 64.);
        assert_eq!(high.channel(0)[24], 16. / 64.);
        assert_eq!(high.channel(1)[25], -18. / 128.);
        let root = render(pcm.clone(), projected(pad, 4), 60)?;
        assert_eq!(root.channel(0)[47], 31.5 / 64.);
        assert_eq!(root.channel(0)[48], 31.5 / 64.);
        assert_eq!(root.channel(0)[31_999], 0.);
        pad.shape.4 = true;
        assert_eq!(
            render(pcm, projected(pad, 0), 60)?.channel(0)[48],
            47. / 64.
        );
        assert!(render(vec![[0.; 2]; 256], projected(pad, 0), 60).is_err());
        Ok(())
    }

    fn session(sample_rate: u32) -> Result<(rizzdaw_cli::Staging, Studio)> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&dir.path().join("Loop.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        song.ctl.set_tempo(937.5)?;
        let path = dir.path().join("Loop.wav");
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..8820_i16 {
            wav.write_sample(i)?;
        }
        wav.finalize()?;
        let track = song.doc().tracks()[0].id();
        song.ctl.import_audio(&path, track, 0)?;
        song.reindex();
        let mut s = Studio::new(song);
        s.select_clip(0, 0);
        crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sampler);
        s.sampler.loops.open = true;
        Ok((dir, s))
    }

    #[test]
    fn native_octave_fixture_projects_both_fade_sides_and_the_attack() -> Result<()> {
        let (_dir, s) = session(24_000)?;
        let (mut source, _) = selected_region(&s)?;
        source.offset = 912;
        source.frames = 512;
        let pad = PadDrag::capture(&s, source, 3);
        let region = Region {
            start: 8,
            end: 24,
            fade: 2,
        };
        let plan = project(&s.song.ctl, pad, Some(570..890), region)?;
        assert_eq!((plan.frames, plan.rate), (1024, 48_000));
        assert_eq!(plan.slice, 192..256);
        assert_eq!(plan.sustain, 16..48);
        assert_eq!(plan.fade, 4);
        Ok(())
    }

    #[test]
    fn absolute_pad_and_loop_edges_own_frame_18_at_native_offset_three() -> Result<()> {
        let (_dir, s) = session(44_100)?;
        let ctl = &s.song.ctl;
        let (mut source, _) = selected_region(&s)?;
        // At 937.5 BPM the two clocks advance 2.94 and 3.2 frames per tick.
        let ticks = Some(1..1501);
        let (_, native) = ctl.sampler_selection(source.clip, ticks.clone())?;
        assert_eq!(native, 3..4413);
        source.offset = 3;
        source.frames = 4410;
        let mut pad = PadDrag::capture(&s, source, 0);
        pad.cuts[0] = 16;
        pad.cuts[1] = 147;
        let full = Region {
            start: 0,
            end: 131,
            fade: 0,
        };
        let plan = project(ctl, pad, ticks.clone(), full)?;
        // Native frame 19 maps to absolute frame 21. The PCM begins at 3.
        assert_eq!(plan.slice, 18..160);
        assert_eq!(plan.sustain, 0..142);
        let mut pcm = ctl.sampler_pcm_job(source.clip, ticks.clone())?()?;
        assert_eq!(pcm.len(), 4800);
        assert_ne!(pcm[17], pcm[18]);
        let expected = pcm[18];
        pcm[..18].fill([f32::NAN; 2]);
        pcm[160..].fill([f32::NAN; 2]);
        let out = render(pcm, plan, ROOT)?;
        assert_eq!([out.channel(0)[142], out.channel(1)[142]], expected);

        pad.cuts[0] = 0;
        pad.cuts[1] = 16;
        let first = Region { end: 16, ..full };
        assert_eq!(project(ctl, pad, ticks.clone(), first)?.slice, 0..18);
        pad.cuts[1] = 147;
        let inner = Region {
            start: 16,
            end: 147,
            fade: 0,
        };
        assert_eq!(project(ctl, pad, ticks.clone(), inner)?.sustain, 18..160);
        pad.shape.4 = true;
        assert_eq!(project(ctl, pad, ticks.clone(), full)?.sustain, 0..142);
        for frames in [4799, 4801] {
            let plan = project(ctl, pad, ticks.clone(), full)?;
            assert!(render(vec![[0.; 2]; frames], plan, ROOT).is_err());
        }
        pad.source.media = rizz_core::MediaId::new();
        assert!(project(ctl, pad, ticks, full).is_err());
        // Tick 2 starts at native 6 (projects to 7) but resident 6.
        // Also reject a matching origin with a mismatched exclusive end.
        for ticks in [2..1502, 1..1502] {
            let (_, range) = ctl.sampler_selection(source.clip, Some(ticks.clone()))?;
            pad.source = Source {
                offset: range.start,
                frames: range.len(),
                ..source
            };
            assert!(project(ctl, pad, Some(ticks), full).is_err());
        }
        Ok(())
    }

    // Hold a real worker result until the test explicitly delivers it to poll.
    fn deliver(s: &mut Studio) -> Result<()> {
        let job = s.sampler.loops.job.as_mut().context("Missing loop job")?;
        let reply = job.receive.recv_timeout(Duration::from_secs(10))?;
        let (send, receive) = mpsc::sync_channel(1);
        send.send(reply).unwrap();
        job.receive = receive;
        Ok(())
    }

    #[test]
    fn late_loop_result_refuses_changed_bytes_retrigger_and_save_as() -> Result<()> {
        let (dir, mut s) = session(44_100)?;
        let (source, audio) = selected_region(&s)?;
        let binding = Binding {
            pad: PadDrag::capture(&s, source, 0),
            ticks: ticks(&s),
            audio: Arc::downgrade(&audio),
            rate: s.song.ctl.render_rate(),
        };
        let mut tx = Tx::default();
        audition(&mut s, &binding, ROOT);
        assert_eq!(poll(&mut s, &mut tx), Some(false));
        deliver(&mut s)?;
        let file = dir.path().join("Loop.wav");
        let bytes = std::fs::read(&file)?;
        let mut changed = bytes.clone();
        changed[128] ^= 1;
        std::fs::write(&file, changed)?;
        assert_eq!(poll(&mut s, &mut tx), Some(false));
        deliver(&mut s)?;
        assert_eq!(poll(&mut s, &mut tx), Some(true));
        assert!(s.sampler.pending.is_none() && s.sampler.preview.is_none());
        std::fs::write(file, bytes)?;

        // A late verification cannot authorize even an identical new press.
        audition(&mut s, &binding, ROOT);
        for _ in 0..2 {
            assert_eq!(poll(&mut s, &mut tx), Some(false));
            deliver(&mut s)?;
        }
        audition(&mut s, &binding, ROOT);
        for _ in 0..2 {
            assert_eq!(poll(&mut s, &mut tx), Some(false));
            assert!(s.sampler.pending.is_none());
            deliver(&mut s)?;
        }
        assert_eq!(poll(&mut s, &mut tx), None);
        assert_eq!(s.sampler.pending.as_ref().unwrap().sample_rate(), 48_000);

        audition(&mut s, &binding, ROOT);
        assert_eq!(poll(&mut s, &mut tx), Some(false));
        deliver(&mut s)?;
        s.song.ctl.save_as(&dir.path().join("Moved.rizz"))?;
        assert!(binding.current(&s));
        assert_eq!(poll(&mut s, &mut tx), Some(true));
        assert!(s.sampler.pending.is_none() && s.sampler.loops.request.is_none());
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
