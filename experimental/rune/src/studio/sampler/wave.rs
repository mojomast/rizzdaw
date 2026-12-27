//! Inline slice editing in native, pre-gain frames. Only the peak lookup uses
//! file coordinates; the markers and the Rack share region-relative cuts.
use super::{Page, Palette, Source, Studio, clamp_cut, native_time, selected_region, snap_attacks};
use rizz_media::{DecodedBuffer, PeakPyramid};
use rune::{El, Phase, Shape, canvas, el};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

#[path = "wave/detect.rs"]
mod detect;
#[path = "wave/edits.rs"]
pub(super) mod edits;
#[cfg(test)]
#[path = "wave/journey.rs"]
pub(super) mod journey;

#[derive(Default)]
pub(super) struct Editor {
    envelope: RefCell<Option<Envelope>>,
    gesture: Option<Gesture>,
    history: Option<edits::History>,
    grid_down: Option<(Binding, Draft, bool)>,
    proposal: Option<Arc<Proposal>>,
    settings: detect::Settings,
}

impl Editor {
    pub(super) fn edge(&self) -> Option<usize> {
        self.gesture.as_ref()?.edge
    }

    pub(super) fn reviewing(&self, s: &Studio) -> bool {
        self.proposal
            .as_ref()
            .is_some_and(|v| v.current(s).is_some())
    }
}

// One projection per editor, never a strong reference to a file or pyramid.
// At most two bins per target column plus unaligned ends, or the pyramid's
// top level (<= 1024 pairs). Zooming past the base level reads < 64 frames
// per target column from PCM once, not on every pointer move.
const MAX_COLUMNS: usize = 2048;

struct Envelope {
    source: Source,
    audio: Weak<DecodedBuffer>,
    peaks: Weak<PeakPyramid>,
    stride: usize,
    lanes: Vec<Vec<(f32, f32)>>,
}

impl Envelope {
    fn project<'a>(
        slot: &'a mut Option<Self>,
        source: Source,
        audio: &Arc<DecodedBuffer>,
        peaks: &Arc<PeakPyramid>,
        width: f32,
    ) -> &'a Self {
        let columns = (width.ceil() as usize).clamp(1, MAX_COLUMNS);
        let resolution = source.frames as f64 / columns as f64;
        let level = &peaks.levels()[peaks.level_for_samples_per_pixel(resolution)];
        let stride = (level.samples_per_pair() as usize).min((resolution as usize).max(1));
        if slot.as_ref().is_some_and(|v| {
            v.source != source
                || v.stride != stride
                || v.audio.as_ptr() != Arc::as_ptr(audio)
                || v.peaks.as_ptr() != Arc::as_ptr(peaks)
        }) {
            *slot = None;
        }
        slot.get_or_insert_with(|| {
            let range = source.offset..source.offset + source.frames;
            let bins = range.start / stride..range.end.div_ceil(stride);
            let lanes = (0..audio.num_channels().min(2))
                .map(|ch| {
                    let pcm = audio.channel(ch);
                    bins.clone()
                        .map(|bin| {
                            let start = bin * stride;
                            let end = start + stride;
                            if start >= range.start
                                && end <= range.end
                                && stride == level.samples_per_pair() as usize
                            {
                                level.min_max(ch, bin).unwrap_or((f32::NAN, f32::NAN))
                            } else {
                                // Never include a neighbouring attack across a trim.
                                pcm[start.max(range.start)..end.min(range.end)]
                                    .iter()
                                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
                                        (lo.min(v), hi.max(v))
                                    })
                            }
                        })
                        .collect()
                })
                .collect();
            Self {
                source,
                audio: Arc::downgrade(audio),
                peaks: Arc::downgrade(peaks),
                stride,
                lanes,
            }
        })
    }

    fn frame(&self, bin: usize) -> usize {
        (bin * self.stride)
            .saturating_sub(self.source.offset % self.stride)
            .min(self.source.frames)
    }
}

#[derive(Clone)]
pub(super) struct Binding {
    session: rizz_core::ProjectId,
    revision: u64,
    ticks: Option<(i64, i64)>,
    page: Page,
    mounted: bool,
    source: Source,
    audio: Weak<DecodedBuffer>,
}

impl Binding {
    pub(super) fn capture(s: &Studio, source: Source, audio: &Arc<DecodedBuffer>) -> Self {
        Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            ticks: crate::timeline_tools::selection(s).map(|r| (r.start, r.end)),
            page: s.page,
            mounted: crate::timeline_tools::sampler_visible(s),
            source,
            audio: Arc::downgrade(audio),
        }
    }

    pub(super) fn same_session(&self, s: &Studio) -> bool {
        self.session == s.session_id
    }

    pub(super) fn current(&self, s: &Studio) -> Option<Arc<DecodedBuffer>> {
        if self.page != s.page || self.mounted != crate::timeline_tools::sampler_visible(s) {
            return None;
        }
        self.same_source(s)
    }

    // The full clip can move between Arrange and the kit. History follows
    // that exact source; mounted callbacks and proposals stay on their page.
    fn same_source(&self, s: &Studio) -> Option<Arc<DecodedBuffer>> {
        if !self.same_session(s)
            || self.revision != s.song.ctl.document_revision()
            || self.ticks != crate::timeline_tools::selection(s).map(|r| (r.start, r.end))
            || !matches!(s.page, Page::Arrange | Page::Sampler)
            || (self.page != s.page && self.ticks.is_some())
            || s.prompt.is_some()
            || s.lost
            || s.record.active()
            || s.performance_take.active()
            || s.automation.active()
            || crate::forge::pending(s)
        {
            return None;
        }
        let (current, pcm) = selected_region(s).ok()?;
        (current == self.source && self.audio.as_ptr() == Arc::as_ptr(&pcm)).then_some(pcm)
    }
}

type Draft = Option<(Source, [usize; 17])>;

// A visual proposal never enters State::boundaries, audition or print until
// explicitly accepted. Re-analysis creates a fresh identity for stale controls.
struct Proposal {
    binding: Binding,
    before: Draft,
    analysis: detect::Analysis,
}

impl Proposal {
    fn start(s: &mut Studio, binding: &Binding, audio: &DecodedBuffer) {
        let source = binding.source;
        let cuts = s.sampler.boundaries(source);
        let analysis = detect::analyze(
            audio,
            source.offset,
            cuts[0]..cuts[16],
            s.sampler.wave.settings,
        );
        s.sampler.wave.proposal = Some(Arc::new(Self {
            binding: binding.clone(),
            before: s.sampler.cuts,
            analysis,
        }));
    }

    fn current(&self, s: &Studio) -> Option<Arc<DecodedBuffer>> {
        if s.sampler.cuts != self.before || s.sampler.wave.gesture.is_some() {
            return None;
        }
        self.binding.current(s)
    }

    fn act(self: &Arc<Self>, s: &mut Studio, action: Review) {
        if !s
            .sampler
            .wave
            .proposal
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(v, self))
        {
            return;
        }
        let Some(audio) = self.current(s) else {
            s.sampler.wave.proposal = None;
            return;
        };
        let settings = &mut s.sampler.wave.settings;
        match action {
            Review::Cancel => s.sampler.wave.proposal = None,
            Review::Apply => {
                if let Some(cuts) = self.analysis.cuts {
                    s.sampler.wave.proposal = None;
                    edits::commit(
                        s,
                        &self.binding,
                        self.before,
                        Some((self.binding.source, cuts)),
                    );
                }
            }
            Review::Sensitivity => {
                settings.sensitivity = settings.sensitivity.next();
                Self::start(s, &self.binding, &audio);
            }
            Review::Gap => {
                settings.gap_ms = match settings.gap_ms {
                    20 => 40,
                    40 => 80,
                    80 => 120,
                    120 => 200,
                    200 => 300,
                    300 => 500,
                    _ => 20,
                };
                Self::start(s, &self.binding, &audio);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Review {
    Sensitivity,
    Gap,
    Apply,
    Cancel,
}

fn review_tools(
    mut panel: El,
    p: &Palette,
    w: f32,
    proposal: &Arc<Proposal>,
    settings: detect::Settings,
) -> (El, f32) {
    let u = p.scale;
    let wrap = w < 560. * u;
    let mut summary = proposal.analysis.summary();
    if proposal.analysis.cuts.is_some() {
        summary.push_str(" · pads play current cuts");
        if proposal
            .before
            .is_some_and(|(source, _)| source == proposal.binding.source)
        {
            summary.push_str(" · Replace keeps trims · Undo cut restores edits");
        }
    }
    let help = "16 pads allow 15 interior cuts. Spare pads split the widest gaps evenly. \
                All attacks must fit; try a lower sensitivity, a wider gap or a shorter selection.";
    panel = panel.child(
        p.label(&summary, 11., 650., p.ink)
            .key("inline-sampler-count")
            .w(if wrap { w } else { w - 292. * u })
            .truncate()
            .label(summary)
            .help(help)
            .absolute(0., if wrap { 31. } else { 6. } * u),
    );
    let gap = format!("Gap {} ms", settings.gap_ms);
    for (action, key, label, offset, width, help) in [
        (
            Review::Sensitivity,
            "inline-sampler-sensitivity",
            settings.sensitivity.label(),
            286.,
            72.,
            "Cycle attack sensitivity: low, medium, high",
        ),
        (
            Review::Gap,
            "inline-sampler-gap",
            gap.as_str(),
            210.,
            80.,
            "Cycle minimum separation between detected attacks (20–500 ms)",
        ),
        (
            Review::Apply,
            "inline-sampler-apply",
            if proposal.before.is_some() {
                "Replace"
            } else {
                "Apply"
            },
            126.,
            64.,
            "Replace interior cuts, keeping both trims. Undo cut restores your previous markers.",
        ),
        (
            Review::Cancel,
            "inline-sampler-cancel",
            "Cancel",
            58.,
            58.,
            "Discard this preview and keep current cuts",
        ),
    ] {
        if action == Review::Apply && proposal.analysis.cuts.is_none() {
            continue;
        }
        let proposal = proposal.clone();
        panel = panel.child(
            p.control_tx(key, label, width, action == Review::Apply, move |s, tx| {
                if tx.key_repeat() {
                    return;
                }
                proposal.act(s, action);
                if tx.focus_visible() && s.sampler.wave.proposal.is_none() {
                    tx.focus_when_shown("inline-sampler-detect", true);
                }
            })
            .help(help)
            .press_on_return()
            .absolute(w - offset * u, 0.),
        );
    }
    (panel, if wrap { 50. } else { 34. } * u)
}

struct Gesture {
    binding: Binding,
    before: Draft,
    last: Draft,
    edge: Option<usize>,
    width: f32,
    // Only a numeric field is relative to the selected pad and uses fine
    // travel. Waveforms always follow horizontal source coordinates.
    field: Option<(usize, crate::precision::Drag)>,
}

impl Gesture {
    fn origin(&self, edge: usize) -> usize {
        let source = self.binding.source;
        self.before
            .filter(|(src, _)| *src == source)
            .map_or_else(|| source.even()[edge], |(_, original)| original[edge])
    }
}

// Keep the moving cut legible even when it belongs to a different pad.
fn cut_tag(
    p: &Palette,
    pad: usize,
    edge: usize,
    frame: usize,
    rate: u32,
    x: f32,
    width: f32,
) -> El {
    let u = p.scale;
    let w = (230. * u).min(width);
    let title = if edge == pad + 1 || edge == 16 {
        format!("End {edge:02}")
    } else {
        format!("Start {:02}", edge + 1)
    };
    let text = format!(
        "{title} · {} · {}",
        native_time(frame, rate),
        super::frame_count(frame)
    );
    el().key("sampler-live-cut")
        .size(w, 19. * u)
        .transition(rune::Transition::none())
        .radius(4. * u)
        .fill(p.ink)
        .center()
        .child(
            p.label(text, 11., 750., p.bg)
                .key("sampler-live-cut-text")
                .w(w - 10. * u)
                .truncate(),
        )
        .absolute((x - w * 0.5).clamp(0., width - w), 7. * u)
}

/// Pad thumbnails stretch to their columns. Show the actual horizontal
/// displacement from the grabbed column alongside the native frame readout.
pub(super) fn strip_feedback(
    s: &Studio,
    p: &Palette,
    source: Source,
    rate: u32,
    width: f32,
    height: f32,
) -> El {
    let u = p.scale;
    let mut layer = el().size(width, height);
    let pad = s.sampler.pad;
    for edge in [pad, pad + 1] {
        let x = width * edge as f32 / 16.;
        layer = layer.child(
            el().size(12. * u, 5. * u)
                .radius(2. * u)
                .fill(p.accent)
                .absolute((x - 6. * u).clamp(0., width - 12. * u), 0.),
        );
    }
    if let Some(g) = &s.sampler.wave.gesture
        && g.binding.source == source
        && let Some(edge) = g.edge
    {
        let frame = s.sampler.boundaries(source)[edge];
        let delta = (frame as f64 - g.origin(edge) as f64) / source.frames as f64;
        let x = width * (edge as f32 / 16. + delta as f32);
        layer = layer
            .child(
                el().key("sampler-live-marker")
                    .transition(rune::Transition::none())
                    .size(2. * u, height)
                    .fill(p.ink)
                    .absolute((x - u).clamp(0., width - 2. * u), 0.),
            )
            .child(cut_tag(p, pad, edge, frame, rate, x, width));
    }
    layer
}

/// The kit stretches each slice to a fixed column. Use its column for hit
/// testing, then share the native-frame drag, cancellation and undo path.
pub(super) fn strip_drag(s: &mut Studio, binding: &Binding, d: &rune::Drag, pad: usize, u: f32) {
    if d.phase == Phase::Down {
        if binding.current(s).is_none() || edits::busy(s) || d.w <= 0. {
            return;
        }
        let width = d.w * 16.;
        let edge = super::nearest_edge(width, pad as f32 * d.w + d.x, 7. * u);
        if edge.is_none() {
            s.sampler.pad = pad;
            return;
        }
        s.sampler.wave.gesture = Some(Gesture {
            binding: binding.clone(),
            before: s.sampler.cuts,
            last: s.sampler.cuts,
            edge,
            width,
            field: None,
        });
    } else {
        finish_drag(s, d, false);
    }
}

fn drag(s: &mut Studio, binding: &Binding, d: &rune::Drag, u: f32, height: f32) {
    if d.phase == Phase::Down {
        if binding.current(s).is_none() || edits::busy(s) || d.w <= 0. {
            return;
        }
        s.sampler.wave.proposal = None;
        let source = binding.source;
        let cuts = s.sampler.boundaries(source);
        let distance = |i: usize| (cuts[i] as f32 / source.frames as f32 * d.w - d.x).abs();
        // Opposite tabs keep both edges of even a one-frame pad reachable.
        let pad = s.sampler.pad;
        let on_tab = |i: usize| {
            let x = cuts[i] as f32 / source.frames as f32 * d.w;
            let center = x.clamp(7. * u, (d.w - 7. * u).max(7. * u));
            (d.x - center).abs() <= 8. * u
        };
        let edge = if d.y <= 7. * u && on_tab(pad) {
            Some(pad)
        } else if d.y >= height - 7. * u && on_tab(pad + 1) {
            Some(pad + 1)
        } else {
            (0..=16)
                .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
                .filter(|&i| distance(i) <= 6. * u)
        };
        s.sampler.wave.gesture = Some(Gesture {
            binding: binding.clone(),
            before: s.sampler.cuts,
            last: s.sampler.cuts,
            edge,
            width: d.w,
            field: None,
        });
        return;
    }
    finish_drag(s, d, false);
}

fn finish_drag(s: &mut Studio, d: &rune::Drag, fine: bool) {
    // Rune can deliver Move/Up to a rebuilt view. Only the Down binding owns
    // this gesture; cancellation must not overwrite a newer draft.
    let Some(mut g) = s.sampler.wave.gesture.take() else {
        return;
    };
    if !g.binding.same_session(s) || s.sampler.cuts != g.last {
        return;
    }
    if d.cancelled()
        || g.binding.current(s).is_none()
        || g.field
            .as_ref()
            .is_some_and(|(pad, _)| *pad != s.sampler.pad)
    {
        s.sampler.cuts = g.before;
        return;
    }
    let source = g.binding.source;
    let mut cuts = s.sampler.boundaries(source);
    if let Some(edge) = g.edge {
        let origin = g.origin(edge);
        let target = if let Some((_, drag)) = &mut g.field {
            let lo = clamp_cut(&cuts, source.frames, edge, 0);
            let hi = clamp_cut(&cuts, source.frames, edge, source.frames);
            drag.sample(d.dx, d.dy, fine)
                .map_or(cuts[edge], |v| lo + (v * (hi - lo) as f64).round() as usize)
        } else {
            // Preserve the grab offset, even with adjacent handles inside
            // the hit tolerance. Vertical travel cannot move a marker.
            let delta =
                (f64::from(d.x - d.start_x) / f64::from(g.width) * source.frames as f64).round();
            (origin as f64 + delta) as usize
        };
        cuts[edge] = clamp_cut(&cuts, source.frames, edge, target);
        g.last = if cuts[edge] == origin {
            g.before
        } else {
            Some((source, cuts))
        };
        if d.phase == Phase::Up {
            edits::commit(s, &g.binding, g.before, g.last);
        } else if s.sampler.cuts != g.last {
            super::stop(s);
            s.sampler.cuts = g.last;
        }
    } else if d.phase == Phase::Up {
        let frame = (d.start_x / g.width * source.frames as f32) as usize;
        if let Some(pad) = cuts
            .windows(2)
            .position(|ab| (ab[0]..ab[1]).contains(&frame))
        {
            super::stop(s);
            s.sampler.pad = pad;
        }
    }
    if d.phase != Phase::Up {
        s.sampler.wave.gesture = Some(g);
    }
}

fn paint(
    s: &Studio,
    p: &Palette,
    envelope: &Envelope,
    preview: Option<&detect::Analysis>,
    w: f32,
    h: f32,
) -> Shape {
    let u = p.scale;
    let source = envelope.source;
    let x = |frame: usize| frame as f32 / source.frames as f32 * w;
    let cuts = preview
        .and_then(|v| v.cuts)
        .unwrap_or_else(|| s.sampler.boundaries(source));
    let pad = s.sampler.pad;
    let left = x(cuts[pad]);
    let right = x(cuts[pad + 1]);
    let mut shape = Shape::with_capacity(2 * envelope.lanes[0].len() + 42)
        .rect([0., 0., w, h], p.bg)
        .rect([left, 0., right - left, h], p.bg.mix(p.accent, 0.2));
    let lane = (h - 6. * u) / envelope.lanes.len() as f32;
    for (ch, bins) in envelope.lanes.iter().enumerate() {
        let mid = 5. * u + (ch as f32 + 0.5) * lane;
        let y = |v: f32| mid - v.clamp(-1., 1.) * lane * 0.45;
        let color = if ch == 0 {
            p.accent
        } else {
            p.tokens.tracks[1]
        };
        shape = shape.rect([0., mid, w, 1.], p.grid);
        if envelope.stride == 1 {
            let pitch = w / source.frames as f32;
            let line = bins
                .iter()
                .enumerate()
                .filter(|(_, (v, _))| v.is_finite())
                .map(|(i, &(v, _))| [(i as f32 + 0.5) * pitch, y(v)])
                .collect::<Vec<_>>();
            if line.len() >= 2 {
                shape = shape.stroke(line, 1.5, color);
            }
            continue;
        }
        for (i, &(lo, hi)) in bins.iter().enumerate() {
            if !lo.is_finite() || !hi.is_finite() {
                continue;
            }
            let a = x(envelope.frame(i));
            let b = x(envelope.frame(i + 1));
            let ink = if a < right && b > left { p.ink } else { color };
            shape = shape.rect([a, y(hi), b - a, (y(lo) - y(hi)).max(1.)], ink);
        }
    }
    let grabbed = s
        .sampler
        .wave
        .gesture
        .as_ref()
        .filter(|g| g.binding.source == source)
        .and_then(|g| g.edge);
    for (i, &cut) in cuts.iter().enumerate() {
        let hit = preview.is_some_and(|v| v.cuts.is_some() && v.is_hit(cut));
        let active = hit || i == pad || i == pad + 1 || grabbed == Some(i);
        let thickness = if active { 2. * u } else { u };
        let ink = if hit || grabbed == Some(i) {
            p.ink
        } else if active {
            p.accent
        } else {
            p.dim
        };
        let px = x(cut);
        let tab = 8. * u;
        shape = shape
            .rect(
                [
                    (px - thickness * 0.5).clamp(0., w - thickness),
                    0.,
                    thickness,
                    h,
                ],
                ink,
            )
            .rect([(px - tab * 0.5).clamp(0., w - tab), 0., tab, 5. * u], ink);
    }
    if preview.is_none() {
        for (px, y) in [(left, 0.), (right, h - 6. * u)] {
            let tab = 14. * u;
            shape = shape.rect([(px - tab * 0.5).clamp(0., w - tab), y, tab, 6. * u], p.ink);
        }
    }
    shape
}

pub(super) fn grid_buttons(
    s: &Studio,
    p: &Palette,
    binding: &Binding,
    kit: bool,
    compact: bool,
) -> El {
    let u = p.scale;
    let before = s.sampler.cuts;
    let source = binding.source;
    let (snap_w, even_w) = if compact { (60., 72.) } else { (112., 90.) };
    let mut group = el().size((snap_w + even_w + 6.) * u, 28. * u);
    for (snap, name, label, x, width) in [
        (
            true,
            "snap",
            if compact { "Snap" } else { "Snap attacks" },
            0.,
            snap_w,
        ),
        (false, "even", "Even cuts", snap_w + 6., even_w),
    ] {
        let key = if kit {
            format!("sampler-{name}")
        } else {
            format!("inline-sampler-{name}")
        };
        let owner = binding.clone();
        let pressed = owner.clone();
        group = group.child(
            p.control_tx(&key, label, width, false, move |s, tx| {
                // Rune can rebuild the callback while a pointer is held.
                // A replacement session must never inherit the old reset.
                if tx.press_point().is_some()
                    && !s.sampler.wave.grid_down.take().is_some_and(|(down, draft, action)| {
                        action == snap && draft == before && down.current(s).is_some()
                    })
                {
                    return;
                }
                if tx.key_repeat() || edits::busy(s) || s.sampler.cuts != before {
                    return;
                }
                let Some(audio) = owner.current(s) else {
                    return;
                };
                let next = if snap {
                    if before.is_some_and(|(src, _)| src == source) {
                        s.notice = "Cuts already edited · preview with Detect in Arrange or reset with Even cuts".into();
                        return;
                    }
                    let range = source.offset..source.offset + source.frames;
                    let left = &audio.channel(0)[range.clone()];
                    let right = &audio.channel(usize::from(audio.num_channels() > 1))[range];
                    Some((source, snap_attacks(left, right, audio.sample_rate(), source.even())))
                } else {
                    None
                };
                edits::commit(s, &owner, before, next);
            })
            .on_pressing_change(move |s: &mut Studio, down, _| {
                if down {
                    s.sampler.wave.grid_down = (!edits::busy(s) && pressed.current(s).is_some())
                        .then(|| (pressed.clone(), before, snap));
                }
            })
            .help(if snap {
                "Snap an unedited grid to nearby attacks. Use Detect in Arrange to review edited cuts."
            } else {
                "Reset all cuts and trims to the even grid. Undo cut restores your markers."
            })
            .press_on_return()
            .absolute(x * u, 0.),
        );
    }
    group
}

/// Size excludes parent margins. Only the toolbar leaves room for Loop pad;
/// the waveform spans the same width as the numbered pads.
pub(super) fn view(
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &Arc<DecodedBuffer>,
    w: f32,
    h: f32,
    inset: f32,
) -> El {
    let u = p.scale;
    let mut panel = el().size(w.max(0.), h.max(0.));
    let channels = if audio.num_channels() > 1 {
        "Stereo"
    } else {
        "Mono"
    };
    let info = format!(
        "{channels} · {} · {} frames at {} Hz · before fades, gain and effects",
        native_time(source.frames, audio.sample_rate()),
        source.frames,
        audio.sample_rate()
    );
    if w < 32. * u || h < 40. * u {
        if h >= 18. * u && w >= 32. * u {
            panel = panel.child(p.label(info, 11., 550., p.dim).w(w).truncate());
        }
        return panel;
    }
    let binding = Binding::capture(s, source, audio);
    let mut top = 0.;
    let toolbar_w = w - inset;
    let tools = h >= 74. * u && toolbar_w >= 288. * u;
    let mut toolbar = el().size(toolbar_w, 28. * u);
    let proposal = s
        .sampler
        .wave
        .proposal
        .as_ref()
        .filter(|v| tools && v.binding.source == source && v.current(s).is_some());
    if let Some(proposal) = proposal {
        (toolbar, top) = review_tools(toolbar, p, toolbar_w, proposal, s.sampler.wave.settings);
    } else if tools {
        top = 34. * u;
        if toolbar_w >= 348. * u {
            toolbar = toolbar.child(
                p.label(&info, 11., 550., p.dim)
                    .key("inline-sampler-wave-time")
                    .w(toolbar_w - 296. * u)
                    .truncate()
                    .help_when_truncated(info.clone())
                    .absolute(0., 6. * u),
            );
        }
        let detect_binding = binding.clone();
        let before = s.sampler.cuts;
        let help = "Preview transient cuts across both channels. 16 pads accept up to 15 \
                    interior cuts. Current cuts stay active until Apply or Replace.";
        toolbar = toolbar.child(
            p.control_tx(
                "inline-sampler-detect",
                "Detect",
                72.,
                false,
                move |s, tx| {
                    if !tx.key_repeat()
                        && !edits::busy(s)
                        && s.sampler.cuts == before
                        && let Some(audio) = detect_binding.current(s)
                    {
                        Proposal::start(s, &detect_binding, &audio);
                        if tx.focus_visible() {
                            tx.focus_when_shown("inline-sampler-cancel", true);
                        }
                    }
                },
            )
            .help(help)
            .press_on_return()
            .absolute(toolbar_w - 286. * u, 0.),
        );
        toolbar = toolbar
            .child(grid_buttons(s, p, &binding, false, false).absolute(toolbar_w - 208. * u, 0.));
    }
    if tools {
        panel = panel.child(toolbar.h(top).absolute(inset, 0.));
    }
    let Some(peaks) = s.song.peaks.get(&source.media).filter(|v| {
        v.frames() == audio.frames() as u64 && usize::from(v.channels()) == audio.num_channels()
    }) else {
        return panel.child(
            p.label("Waveform unavailable", 12., 600., p.dim)
                .absolute(0., top),
        );
    };
    let height = h - top;
    let mut cache = s.sampler.wave.envelope.borrow_mut();
    let envelope = Envelope::project(&mut cache, source, audio, peaks, w);
    let shape = paint(s, p, envelope, proposal.map(|v| &v.analysis), w, height);
    let pad = s.sampler.pad;
    let proposed = proposal.and_then(|v| v.analysis.cuts);
    let cuts = proposed.unwrap_or_else(|| s.sampler.boundaries(source));
    // Keep the number attached to the actual slice, including after uneven
    // cuts and trims. A one-frame slice still gets a readable, bounded tag.
    let center = (cuts[pad] + cuts[pad + 1]) as f32 * 0.5 / source.frames as f32 * w;
    let tag_w = (50. * u).min(w);
    let caption = if w >= 50. * u {
        format!("Pad {:02}", pad + 1)
    } else {
        format!("{:02}", pad + 1)
    };
    let tag = if let Some(edge) = s.sampler.wave.edge() {
        let frame = cuts[edge];
        cut_tag(
            p,
            pad,
            edge,
            frame,
            audio.sample_rate(),
            w * frame as f32 / source.frames as f32,
            w,
        )
    } else {
        rune::row()
            .size(tag_w, 17. * u)
            .key("inline-sampler-wave-tag")
            .transition(rune::Transition::none())
            .radius(3. * u)
            .fill(if proposed.is_some() { p.ink } else { p.accent })
            .justify_center()
            .center_y()
            .child(
                p.label(caption, 11., 780., p.bg)
                    .key("inline-sampler-wave-pad"),
            )
            .absolute((center - tag_w * 0.5).clamp(0., w - tag_w), 6. * u)
    };
    let wave = el()
        .key("inline-sampler-wave")
        .size(w, height)
        .absolute(0., top)
        .child(canvas(shape.view_box(w, height)).size(w, height))
        .child(tag);
    if let Some(proposal) = proposal {
        let help = if proposal.analysis.cuts.is_some() {
            "Bright markers show detected attacks. Pads play current cuts until Apply or Replace. \
             Cancel to resume manual editing."
        } else {
            "Showing current cuts. Adjust sensitivity or gap to preview a replacement."
        };
        return panel.child(
            wave.label(format!(
                "{} · pad {:02} · {help}",
                proposal.analysis.summary(),
                pad + 1
            ))
            .help(help),
        );
    }
    panel.child(
        wave.label(format!(
            "{info} · pad {:02}, slice {:02} selected",
            pad + 1,
            pad + 1
        ))
        .help("Click a slice to select its pad. Drag a marker to trim. For close cuts, drag the top Start or bottom End tab. Escape cancels.")
        .on_drag(move |s: &mut Studio, d, tx| {
            drag(s, &binding, d, u, height);
            tx.instant();
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    #[test]
    fn cached_stereo_keeps_signed_attacks_inside_unaligned_trims() {
        let source = Source {
            clip: rizz_core::ClipId::new(),
            media: rizz_core::MediaId::new(),
            offset: 67,
            frames: 530_000,
        };
        let mut left = vec![0.; 530_068];
        let mut right = left.clone();
        left[66] = -1.;
        left[67] = 0.75;
        right[12_345] = 1.;
        right[530_066] = -0.25;
        right[530_067] = 1.;
        let audio = Arc::new(DecodedBuffer::new(vec![left, right], 48_000).unwrap());
        let peaks = Arc::new(PeakPyramid::from_buffer(&audio));
        let mut cache = None;
        let wave = Envelope::project(&mut cache, source, &audio, &peaks, 9000.);
        assert!(wave.lanes[0].len() <= MAX_COLUMNS * 2 + 2);
        assert_eq!(wave.lanes[0][0], (0., 0.75));
        assert_eq!(wave.lanes[1].last(), Some(&(-0.25, 0.)));
        assert_eq!(wave.lanes[1][12_345 / wave.stride], (0., 1.));
        assert_eq!(wave.frame(wave.lanes[0].len()), 530_000);
        let bins = wave.lanes[0].as_ptr();
        let again = Envelope::project(&mut cache, source, &audio, &peaks, 8192.);
        assert_eq!(again.lanes[0].as_ptr(), bins);
        let shorter = Source {
            offset: 68,
            frames: 529_999,
            ..source
        };
        let retrim = Envelope::project(&mut cache, shorter, &audio, &peaks, 8192.);
        assert_eq!(retrim.lanes[0][0], (0., 0.));
    }

    #[test]
    fn wave_select_drag_cancel_and_rebind_are_draft_only() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        let (track, clip) = s
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .find_map(|(t, track)| {
                track
                    .clips()
                    .iter()
                    .position(|clip| {
                        s.song.peaks.contains_key(&clip.media())
                            && s.song.ctl.sampler_region(clip.id()).is_ok()
                    })
                    .map(|c| (t, c))
            })
            .expect("playable audio fixture");
        s.select_clip(track, clip);
        let (source, _) = selected_region(&s)?;
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 960., 640., 1.);
                let (source, audio) = selected_region(s).unwrap();
                view(s, &p, source, &audio, 960., 160., 0.)
            },
            (960., 160.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("inline-sampler-wave"))
            .unwrap()
            .rect;
        let y = y + h / 2.;
        let edge = x + w / 4.;
        rt.pointer_down(edge + w / 32., y);
        rt.pointer_up(edge + w / 32., y);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.pad, 4);
        rt.pointer_down(edge + 2., y);
        rt.pointer_move(edge + w, y);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source)[4], source.even()[5] - 1);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(rt.state.sampler.cuts.is_none());
        rt.pointer_down(edge, y);
        rt.pointer_move(edge + 20., y);
        rt.pointer_up(edge + 20., y);
        rt.frame(0.016);
        let moved = rt.state.sampler.boundaries(source);
        assert!(moved[4] > source.even()[4]);
        rt.click("inline-sampler-snap");
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source), moved);
        rt.click("inline-sampler-detect");
        rt.frame(0.016);
        let first = rt.state.sampler.wave.proposal.clone().unwrap();
        for key in ["inline-sampler-sensitivity", "inline-sampler-gap"] {
            rt.click(key);
            rt.frame(0.016);
            assert_eq!(rt.state.sampler.boundaries(source), moved);
        }
        first.act(&mut rt.state, Review::Cancel);
        assert!(rt.state.sampler.wave.proposal.is_some());
        rt.click("inline-sampler-cancel");
        rt.frame(0.016);
        assert!(rt.state.sampler.wave.proposal.is_none());
        assert_eq!(rt.state.sampler.boundaries(source), moved);
        rt.pointer_down(edge + 20., y);
        rt.frame(0.016);
        rt.state.session_id = rizz_core::ProjectId::new();
        rt.frame(0.016);
        rt.pointer_up(edge - 20., y);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source), moved);
        rt.click("inline-sampler-even");
        rt.frame(0.016);
        assert!(rt.state.sampler.cuts.is_none());
        rt.click("inline-sampler-snap");
        rt.frame(0.016);
        assert!(rt.state.sampler.cuts.is_some());
        assert!(
            rt.state
                .sampler
                .boundaries(source)
                .windows(2)
                .all(|ab| ab[0] < ab[1])
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
