//! Inline slice editing in native, pre-gain frames. Only the peak lookup uses
//! file coordinates; the markers and the Rack share region-relative cuts.
use super::{Palette, Source, Studio, clamp_cut, selected_region, snap_attacks};
use rizz_media::{DecodedBuffer, PeakPyramid};
use rune::{El, Phase, Shape, canvas, el};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

#[path = "wave/detect.rs"]
mod detect;

#[derive(Default)]
pub(super) struct Editor {
    envelope: RefCell<Option<Envelope>>,
    gesture: Option<Gesture>,
    proposal: Option<Arc<Proposal>>,
    settings: detect::Settings,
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
struct Binding {
    session: rizz_core::ProjectId,
    revision: u64,
    mounted: bool,
    source: Source,
    audio: Weak<DecodedBuffer>,
}

impl Binding {
    fn current(&self, s: &Studio) -> Option<Arc<DecodedBuffer>> {
        if self.session != s.session_id
            || self.revision != s.song.ctl.document_revision()
            || self.mounted != crate::timeline_tools::sampler_visible(s)
            || s.page != super::Page::Arrange
            || s.prompt.is_some()
            || s.lost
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
                    s.sampler.cuts = Some((self.binding.source, cuts));
                    s.sampler.wave.proposal = None;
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
    let summary = proposal.analysis.summary();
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
            "Replace interior cuts with this preview, keeping both trim edges",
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
            p.control(key, label, width, action == Review::Apply, move |s| {
                proposal.act(s, action)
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
}

fn drag(s: &mut Studio, binding: &Binding, d: &rune::Drag, u: f32) {
    if d.phase == Phase::Down {
        s.sampler.wave.gesture = None;
        if binding.current(s).is_none() || d.w <= 0. {
            return;
        }
        s.sampler.wave.proposal = None;
        let source = binding.source;
        let cuts = s.sampler.boundaries(source);
        let distance = |i: usize| (cuts[i] as f32 / source.frames as f32 * d.w - d.x).abs();
        let edge = (0..=16)
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
            .filter(|&i| distance(i) <= 6. * u);
        s.sampler.wave.gesture = Some(Gesture {
            binding: binding.clone(),
            before: s.sampler.cuts,
            last: s.sampler.cuts,
            edge,
            width: d.w,
        });
        return;
    }
    // Rune can deliver Move/Up to a rebuilt view. Only the Down binding owns
    // this gesture; cancellation must not overwrite a newer draft.
    let Some(mut g) = s.sampler.wave.gesture.take() else {
        return;
    };
    if g.binding.session != s.session_id || s.sampler.cuts != g.last {
        return;
    }
    if d.cancelled() || g.binding.current(s).is_none() {
        s.sampler.cuts = g.before;
        return;
    }
    let source = g.binding.source;
    let mut cuts = s.sampler.boundaries(source);
    if let Some(edge) = g.edge {
        // Travel relative to the press keeps the original grab offset, even
        // when two handles are much closer together than the hit tolerance.
        let origin = g
            .before
            .filter(|(src, _)| *src == source)
            .map_or_else(|| source.even()[edge], |(_, original)| original[edge]);
        let delta =
            (f64::from(d.x - d.start_x) / f64::from(g.width) * source.frames as f64).round();
        let target = (origin as f64 + delta) as usize;
        cuts[edge] = clamp_cut(&cuts, source.frames, edge, target);
        g.last = if cuts[edge] == origin {
            g.before
        } else {
            Some((source, cuts))
        };
        s.sampler.cuts = g.last;
    } else if d.phase == Phase::Up {
        let frame = (d.start_x / g.width * source.frames as f32) as usize;
        if let Some(pad) = cuts
            .windows(2)
            .position(|ab| (ab[0]..ab[1]).contains(&frame))
        {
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
    shape
}

/// Size excludes parent margins. Reserve 40 logical points, or 74 with tools.
pub(super) fn view(
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &Arc<DecodedBuffer>,
    w: f32,
    h: f32,
) -> El {
    let u = p.scale;
    let mut panel = el().size(w.max(0.), h.max(0.));
    let channels = if audio.num_channels() > 1 {
        "Stereo"
    } else {
        "Mono"
    };
    let info = format!(
        "{channels} · {} frames · raw source before fades, gain and effects",
        source.frames
    );
    if w < 32. * u || h < 40. * u {
        if h >= 18. * u && w >= 32. * u {
            panel = panel.child(p.label(info, 11., 550., p.dim).w(w).truncate());
        }
        return panel;
    }
    let binding = Binding {
        session: s.session_id,
        revision: s.song.ctl.document_revision(),
        mounted: crate::timeline_tools::sampler_visible(s),
        source,
        audio: Arc::downgrade(audio),
    };
    let mut top = 0.;
    let tools = h >= 74. * u && w >= 288. * u;
    let proposal = s
        .sampler
        .wave
        .proposal
        .as_ref()
        .filter(|v| tools && v.binding.source == source && v.current(s).is_some());
    if let Some(proposal) = proposal {
        (panel, top) = review_tools(panel, p, w, proposal, s.sampler.wave.settings);
    } else if tools {
        top = 34. * u;
        if w >= 348. * u {
            panel = panel.child(
                p.label(&info, 11., 550., p.dim)
                    .w(w - 296. * u)
                    .truncate()
                    .absolute(0., 6. * u),
            );
        }
        let detect_binding = binding.clone();
        let before = s.sampler.cuts;
        let help = "Preview transient cuts across both channels. 16 pads accept up to 15 \
                    interior cuts. Current cuts stay active until Apply or Replace.";
        panel = panel.child(
            p.control("inline-sampler-detect", "Detect", 72., false, move |s| {
                if s.sampler.wave.gesture.is_none()
                    && s.sampler.cuts == before
                    && let Some(audio) = detect_binding.current(s)
                {
                    Proposal::start(s, &detect_binding, &audio);
                }
            })
            .help(help)
            .press_on_return()
            .absolute(w - 286. * u, 0.),
        );
        for (snap, key, label, offset, width) in [
            (true, "inline-sampler-snap", "Snap attacks", 208., 112.),
            (false, "inline-sampler-even", "Even cuts", 90., 90.),
        ] {
            let binding = binding.clone();
            panel = panel.child(
                p.control(key, label, width, false, move |s| {
                    let Some(audio) = binding.current(s) else {
                        return;
                    };
                    if s.sampler.wave.gesture.is_some() || s.sampler.cuts != before {
                        return;
                    }
                    if snap && before.is_some_and(|(src, _)| src == source) {
                        s.notice = "Cuts already edited · use Detect to preview a replacement or Even cuts to reset".into();
                        return;
                    }
                    s.sampler.wave.proposal = None;
                    let range = source.offset..source.offset + source.frames;
                    s.sampler.cuts = if snap {
                        let left = &audio.channel(0)[range.clone()];
                        let right = &audio.channel(usize::from(audio.num_channels() > 1))[range];
                        Some((
                            source,
                            snap_attacks(left, right, audio.sample_rate(), source.even()),
                        ))
                    } else {
                        None
                    };
                })
                .help(if snap {
                    "Snap an unedited grid to nearby attacks"
                } else {
                    "Reset all cuts and trims to the even grid"
                })
                .press_on_return()
                .absolute(w - offset * u, 0.),
            );
        }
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
    let wave = el()
        .key("inline-sampler-wave")
        .size(w, height)
        .absolute(0., top)
        .child(canvas(shape.view_box(w, height)).size(w, height));
    if let Some(proposal) = proposal {
        let help = if proposal.analysis.cuts.is_some() {
            "Bright markers show detected attacks. Pads play current cuts until Apply or Replace. \
             Cancel to resume manual editing."
        } else {
            "Showing current cuts. Adjust sensitivity or gap to preview a replacement."
        };
        return panel.child(wave.label(proposal.analysis.summary()).help(help));
    }
    panel.child(
        wave.label(format!("{info} · slice {} selected", s.sampler.pad + 1))
            .help("Click a slice to select its pad. Drag a marker to trim; Escape cancels.")
            .on_drag(move |s: &mut Studio, d, tx| {
                drag(s, &binding, d, u);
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
                view(s, &p, source, &audio, 960., 160.)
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
