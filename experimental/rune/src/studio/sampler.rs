//! Native slice editor. The draft follows selection; printing commits audio.
use super::{Page, Palette, Studio};
use rizz_core::{ClipId, MediaId};
use rizz_engine::rack::Rack;
use rizz_media::DecodedBuffer;
use rizzdaw_rune::controller::browser_preview::Audition;
use rune::{El, canvas, el};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Source {
    clip: ClipId,
    media: MediaId,
    offset: usize,
    frames: usize,
}

impl Source {
    fn even(self) -> [usize; 17] {
        std::array::from_fn(|i| self.frames * i / 16)
    }
}

// Source coordinates are native frames, independent of tuning and the output
// clock. Keep the integer coordinate for edits; round only the companion text.
fn native_time(frames: usize, rate: u32) -> String {
    if rate == 0 {
        return "—".into();
    }
    if frames < rate as usize {
        format!("{:.3} ms", frames as f64 * 1000. / f64::from(rate))
    } else {
        format!("{:.3} s", frames as f64 / f64::from(rate))
    }
}

fn frame_count(frames: usize) -> String {
    if frames == 1 {
        "1 frame".into()
    } else {
        format!("{frames} frames")
    }
}

// Seek a sharp stereo energy rise near each beat division. Disjoint search
// windows keep quiet beats on the grid and never collapse adjacent slices.
fn snap_attacks(left: &[f32], right: &[f32], rate: u32, mut cuts: [usize; 17]) -> [usize; 17] {
    let radius = (left.len() / 48).min(rate as usize / 12);
    let window = (rate as usize / 500).min(radius);
    if window == 0 {
        return cuts;
    }
    let level = |i: usize| left[i].abs().max(right[i].abs());
    for edge in &mut cuts[1..16] {
        let lo = *edge - radius;
        let hi = *edge + radius;
        let mut before: f32 = (lo - window..lo).map(level).sum();
        let mut after: f32 = (lo..lo + window).map(level).sum();
        let mut best = window as f32 * 0.01;
        for i in lo..=hi {
            let score = after - 2. * before;
            if score > best {
                best = score;
                *edge = i;
            }
            before += level(i) - level(i - window);
            after += level(i + window) - level(i);
        }
    }
    cuts
}

// Wave-strip hit-testing: edges sit at the fixed column boundaries, so a
// press within `tolerance` points of one grabs it. Interior cuts clamp one
// frame inside their neighbours; the outer cuts trim the whole region.
fn nearest_edge(width: f32, x: f32, tolerance: f32) -> Option<usize> {
    let pitch = width / 16.;
    let edge = (x / pitch).round();
    if !(0. ..=16.).contains(&edge) || (edge * pitch - x).abs() > tolerance {
        return None;
    }
    Some(edge as usize)
}

fn clamp_cut(cuts: &[usize; 17], frames: usize, edge: usize, target: usize) -> usize {
    let lo = if edge == 0 { 0 } else { cuts[edge - 1] + 1 };
    let hi = if edge == 16 {
        frames
    } else {
        cuts[edge + 1] - 1
    };
    target.clamp(lo, hi)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Strike {
    pad: usize,
    velocity: u8,
    repeats: u8,
}

fn ordered() -> [Option<Strike>; 16] {
    std::array::from_fn(|pad| {
        Some(Strike {
            pad,
            velocity: 127,
            repeats: 1,
        })
    })
}

#[path = "ctxmenu/sampler.rs"]
pub(crate) mod arrangement;
#[cfg(test)]
#[path = "sampler/drop_journey.rs"]
mod drop_journey;
#[path = "sampler/loop_editor.rs"]
mod loop_editor;
#[cfg(test)]
#[path = "sampler/pad_flow.rs"]
mod pad_flow;
#[path = "sampler/pads.rs"]
mod pads;
#[path = "sampler/wave.rs"]
mod wave;

pub struct State {
    wave: wave::Editor,
    loops: loop_editor::Editor,
    groove_track: Option<rizz_core::TrackId>,
    bank_open: bool,
    bank_preview: Option<PadDrag>,
    pad: usize,
    pitch: [i8; 16],
    attack: [u16; 16],
    decay: [u16; 16],
    gain: [i8; 16],
    reverse: [bool; 16],
    cuts: Option<(Source, [usize; 17])>,
    nudge: usize,
    velocity: u8,
    repeats: u8,
    swing: u8,
    steps: [Option<Strike>; 16],
    control_drag: Option<ControlDrag>,
    preview: Option<Source>,
    pending: Option<Arc<DecodedBuffer>>,
    output: Audition,
}

impl Default for State {
    fn default() -> Self {
        Self {
            wave: Default::default(),
            loops: Default::default(),
            groove_track: None,
            bank_open: false,
            bank_preview: None,
            pad: 0,
            pitch: [0; 16],
            attack: [0; 16],
            decay: [0; 16],
            gain: [0; 16],
            reverse: [false; 16],
            cuts: None,
            nudge: 128,
            velocity: 127,
            repeats: 1,
            swing: 0,
            steps: ordered(),
            control_drag: None,
            preview: None,
            pending: None,
            output: Audition::default(),
        }
    }
}

struct ControlDrag {
    owner: wave::Binding,
    pad: usize,
    index: usize,
    before: i32,
    last: i32,
    relative: Option<crate::precision::Drag>,
}

impl State {
    fn control(&self, pad: usize, k: usize) -> (i32, i32, i32, i32) {
        match k {
            0 => (i32::from(self.pitch[pad]), -12, 12, 1),
            1 => (i32::from(self.gain[pad]), -60, 6, 1),
            2 => (i32::from(self.decay[pad]), 0, 2000, 25),
            3 => (i32::from(self.swing), 0, 60, 5),
            _ => (i32::from(self.attack[pad]), 0, 200, 5),
        }
    }

    fn set_control(&mut self, pad: usize, k: usize, value: i32) {
        let (_, lo, hi, _) = self.control(pad, k);
        let value = value.clamp(lo, hi);
        match k {
            0 => self.pitch[pad] = value as i8,
            1 => self.gain[pad] = value as i8,
            2 => self.decay[pad] = value as u16,
            3 => self.swing = value as u8,
            _ => self.attack[pad] = value as u16,
        }
    }

    fn boundaries(&self, source: Source) -> [usize; 17] {
        self.cuts
            .filter(|(src, _)| *src == source)
            .map_or_else(|| source.even(), |(_, cuts)| cuts)
    }

    #[cfg(test)]
    fn move_cut(&mut self, source: Source, edge: usize, forward: bool) {
        let mut cuts = self.boundaries(source);
        let target = if forward {
            cuts[edge].saturating_add(self.nudge)
        } else {
            cuts[edge].saturating_sub(self.nudge)
        };
        let target = clamp_cut(&cuts, source.frames, edge, target);
        if cuts[edge] != target {
            cuts[edge] = target;
            self.cuts = Some((source, cuts));
        }
    }

    fn place(&mut self, i: usize) {
        let hit = Strike {
            pad: self.pad,
            velocity: self.velocity,
            repeats: self.repeats,
        };
        self.steps[i] = (self.steps[i] != Some(hit)).then_some(hit);
    }

    fn rack(&self) -> anyhow::Result<Rack> {
        let mut rack = Rack::preset("empty").map_err(anyhow::Error::msg)?;
        rack.resize(16, 16).map_err(anyhow::Error::msg)?;
        rack.swing = self.swing;
        for (i, pad) in rack.pads.iter_mut().enumerate() {
            pad.sound = format!("slice:{}", i + 1);
            pad.pitch = self.pitch[i];
            pad.attack_ms = self.attack[i];
            pad.decay_ms = self.decay[i];
            pad.gain_db = f32::from(self.gain[i]);
            for (col, step) in self.steps.iter().enumerate() {
                if let Some(hit) = step.filter(|hit| hit.pad == i) {
                    pad.steps[col] = hit.velocity;
                    pad.expression[0].ratchets[col] = hit.repeats;
                }
            }
        }
        Ok(rack)
    }
}

fn selected_region(s: &Studio) -> anyhow::Result<(Source, Arc<DecodedBuffer>)> {
    let clip = s
        .selected()
        .ok_or_else(|| anyhow::anyhow!("Select an audio clip to play slices"))?;
    // Full-page thumbnails and Print both use the whole trimmed clip. Only
    // the Arrange editor follows the ruler's optional time selection.
    let ticks = if s.page == Page::Sampler {
        None
    } else {
        crate::timeline_tools::selection(s).map(|r| r.start..r.end)
    };
    let (audio, range) = s.song.ctl.sampler_selection(clip.id(), ticks)?;
    Ok((
        Source {
            clip: clip.id(),
            media: clip.media(),
            offset: range.start,
            frames: range.len(),
        },
        audio,
    ))
}

// Match the single-pad print path: the Rack reads one of sixteen equal slots
// and applies the pad's pitch, gain, envelope and de-click ramps itself.
fn render_hit(s: &Studio, source: Source, pad: usize) -> anyhow::Result<DecodedBuffer> {
    let (current, audio) = selected_region(s)?;
    anyhow::ensure!(source == current, "Sampler source changed");
    let a = &s.sampler;
    let cuts = a.boundaries(source);
    let width = cuts[pad + 1] - cuts[pad];
    anyhow::ensure!(
        width <= 187_500,
        "Trim slices to at most 187,500 frames each"
    );
    let mut bank = vec![[0.; 2]; 16 * width];
    let slot = &mut bank[pad * width..(pad + 1) * width];
    let start = source.offset + cuts[pad];
    let left = audio.channel(0);
    let right = audio.channel(usize::from(audio.num_channels() > 1));
    for (i, frame) in slot.iter_mut().enumerate() {
        *frame = [left[start + i], right[start + i]];
    }
    if a.reverse[pad] {
        slot.reverse();
    }
    let rate = audio.sample_rate();
    let pcm = a
        .rack()?
        .hit(pad, rate, Some(&bank))
        .map_err(anyhow::Error::msg)?;
    // Rack::hit renders at full velocity. Scale just the bank audition;
    // inline one-shots and Print pad keep their original level.
    let strength = if s.page == Page::Sampler {
        f32::from(a.velocity) / 127.
    } else {
        1.
    };
    let (left, right) = pcm
        .into_iter()
        .map(|[l, r]| (l * strength, r * strength))
        .unzip();
    DecodedBuffer::new(vec![left, right], rate).ok_or_else(|| anyhow::anyhow!("Invalid pad audio"))
}

pub(super) fn stop(s: &mut Studio) {
    s.sampler.loops.cancel();
    s.sampler.bank_preview = None;
    s.sampler.pending = None;
    s.sampler.preview = None;
    s.sampler.output.stop();
}

fn audition(s: &mut Studio, source: Source, pad: usize) {
    stop(s);
    match render_hit(s, source, pad) {
        Ok(buffer) => {
            s.sampler.pad = pad;
            if crate::preview_allowed(s) || cfg!(test) {
                if s.page == Page::Sampler {
                    s.sampler.bank_preview = Some(PadDrag::capture(s, source, pad));
                }
                s.sampler.preview = Some(source);
                s.sampler.pending = Some(Arc::new(buffer));
            } else {
                s.notice = "Pad rendered · audio output unavailable".into();
            }
        }
        Err(e) => s.notice = e.to_string(),
    }
}

// As with Takes, only open the independent output after the transport poll.
pub(super) fn commit_preview(s: &mut Studio, tx: &mut rune::Tx, allowed: bool) -> bool {
    let Some(source) = s.sampler.preview else {
        return false;
    };
    let visible = match s.sampler.bank_preview {
        Some(hit) => pads::current(s, hit),
        None => crate::timeline_tools::sampler_visible(s),
    };
    if !allowed
        || cfg!(test)
        || std::env::var_os("RIZZ_TEST_HEADLESS").as_deref() == Some(std::ffi::OsStr::new("1"))
        || !visible
        || s.prompt.is_some()
        || !selected_region(s).is_ok_and(|(current, _)| current == source)
    {
        stop(s);
        return true;
    }
    if let Some(changed) = loop_editor::poll(s, tx) {
        return changed;
    }
    if let Some(buffer) = s.sampler.pending.take() {
        let frames = buffer.frames();
        if let Err(e) = s.sampler.output.play(buffer, false, 0.8, 0, frames) {
            s.notice = format!("Pad output unavailable: {e}");
            stop(s);
            return true;
        }
    }
    s.sampler.output.poll();
    if s.sampler.output.is_playing() {
        tx.wake_after(std::time::Duration::from_millis(32));
        false
    } else {
        stop(s);
        true
    }
}

// Recheck before navigating or committing: stop() cancels a pending loop gesture.
fn can_leave_draft(s: &mut Studio) -> bool {
    if wave::edits::busy(s) {
        s.notice =
            "Finish the drag or resolve the cut preview with Apply, Replace or Cancel".into();
    } else if s.record.active()
        || s.performance_take.active()
        || s.automation.active()
        || crate::forge::pending(s)
    {
        s.notice = "Finish the current pass or draft first".into();
    } else if s.prompt.is_some() {
        s.notice = "Close the dialog first".into();
    } else {
        return true;
    }
    false
}

fn can_commit(s: &mut Studio) -> bool {
    if !can_leave_draft(s) {
        return false;
    }
    if s.playing || s.song.ctl.playback_pending_or_active() {
        s.notice = "Stop and recheck the playhead before placing audio or MIDI".into();
    } else if s.lost {
        s.notice = "Restore audio before placing audio or MIDI".into();
    } else {
        return true;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PadDrag {
    session: rizz_core::ProjectId,
    revision: u64,
    source: Source,
    pub(super) pad: usize,
    cuts: [usize; 17],
    shape: (i8, u16, u16, i8, bool),
}

impl PadDrag {
    // A redraw may replace the release callback while the pointer is down.
    // Retire the old hit target when the source, pad or destination changes.
    fn scoped(
        self,
        action: &str,
        destination: impl std::fmt::Debug,
        width: f32,
        u: f32,
        face: El,
    ) -> El {
        let source = self.source;
        el().key(format!(
            "{action}-{}-{}-{}-{}-{}-{}-{}-{:?}-{:?}-{destination:?}",
            self.session,
            self.revision,
            source.clip,
            source.media,
            source.offset,
            source.frames,
            self.pad,
            self.cuts,
            self.shape
        ))
        .size(width * u, 28. * u)
        .child(face.absolute(0., 0.))
    }

    fn capture(s: &Studio, source: Source, pad: usize) -> Self {
        let a = &s.sampler;
        Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            source,
            pad,
            cuts: a.boundaries(source),
            shape: (
                a.pitch[pad],
                a.attack[pad],
                a.decay[pad],
                a.gain[pad],
                a.reverse[pad],
            ),
        }
    }

    fn current_kit(self, s: &Studio) -> bool {
        s.page == Page::Sampler
            && self == Self::capture(s, self.source, s.sampler.pad)
            && selected_region(s).is_ok_and(|(current, _)| current == self.source)
    }

    pub(super) fn place(&self, s: &mut Studio, lane: Option<usize>, at: i64) {
        let Some(target) = lane
            .and_then(|index| s.song.doc().tracks().get(index))
            .map(|track| track.id())
        else {
            s.notice = "Drop a slice on an existing audio lane".into();
            return;
        };
        if !can_commit(s) {
            return;
        }
        let current = Self::capture(s, self.source, self.pad);
        if self.session != current.session
            || self.revision != current.revision
            || self.cuts != current.cuts
            || self.shape != current.shape
            || !crate::timeline_tools::sampler_visible(s)
            || !selected_region(s).is_ok_and(|(source, _)| source == self.source)
        {
            s.notice = "Slice changed · drag it again".into();
            return;
        }
        stop(s);
        let rack = s.sampler.rack();
        let reverse = s.sampler.reverse;
        let ticks = crate::timeline_tools::selection(s).map(|r| r.start..r.end);
        s.run(|ctl| {
            ctl.place_sampler_on_track(
                self.source.clip,
                &rack?,
                Some(self.pad),
                self.cuts,
                reverse,
                Some((ticks, at)),
                Some(target),
            )
            .map(|_| ())
        });
        if s.notice.is_empty() {
            s.notice = format!(
                "Pad {} printed as audio at tick {at} · original kept",
                self.pad + 1
            );
        }
    }
}

// Report the mix state, never promise audible output (including on a silent driver).
fn mix_state(s: &Studio, track: &rizz_core::Track) -> &'static str {
    if track.mute() {
        "muted"
    } else {
        match s.song.ctl.track_gate_open(track.id()) {
            Some(false) => "outside solo",
            Some(true) => "unmuted",
            None => "mix unchanged",
        }
    }
}

fn reveal_groove(s: &mut Studio, tx: &mut rune::Tx, track: rizz_core::TrackId, take: ClipId) {
    // An empty starter can be filled in place, so follow the returned ID.
    let tracks = s.song.doc().tracks();
    let Some((lane, index)) = tracks
        .iter()
        .enumerate()
        .find(|(_, t)| t.id() == track)
        .and_then(|(lane, t)| {
            t.clips()
                .iter()
                .position(|c| c.id() == take)
                .map(|i| (lane, i))
        })
    else {
        s.notice =
            "Select the MIDI clip to edit Forge notes · original kept · no kit linked".into();
        return;
    };
    let notice = format!(
        "Forge {:02} MIDI · no kit linked · original {:02} {}",
        lane + 1,
        s.track + 1,
        mix_state(s, &tracks[s.track])
    );
    crate::timeline_tools::close(s);
    s.select_clip(lane, index);
    s.reveal_track();
    #[cfg(feature = "workspace-experimental")]
    crate::workspace::route_editor(s, Page::Notes);
    tx.focus_when_shown("notes-grid", true);
    s.notice = notice;
}

/// Arrange strip: 528 × 76 logical points, or 320 × 144 with wrapped rows.
pub(super) fn inline_view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let mut panel = el().key("inline-sampler").size(w, h).fill(p.panel);
    let (source, audio) = match selected_region(s) {
        Ok(pair) => pair,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 12., 650., p.dim)
                    .key("inline-sampler-source-error")
                    .w((w - 16. * u).max(0.))
                    .truncate()
                    .help(format!("{e}. Select an audio clip or a ruler range inside it. The 4 × 4 kit requires the whole trimmed clip."))
                    .absolute(8. * u, 12. * u),
            );
        }
    };
    let a = &s.sampler;
    let wide = w >= 528. * u;
    let columns = if wide { 16 } else { 8 };
    let pitch = (w / u - 12.) / columns as f32;
    let binding = wave::Binding::capture(s, source, &audio);
    for i in 0..16 {
        panel = panel.child(
            pads::inline(s, p, &binding, PadDrag::capture(s, source, i), pitch - 4.).absolute(
                (8. + (i % columns) as f32 * pitch) * u,
                (8. + (i / columns) as f32 * 34.) * u,
            ),
        );
    }
    let cuts = a.boundaries(source);
    let y = if wide { 42. } else { 76. } * u;
    panel = wave::edits::edges(panel, s, p, source, &audio, y, false);
    let y = if wide { y } else { y + 34. * u };
    let at = s.position;
    let hit = PadDrag::capture(s, source, a.pad);
    let kit = w >= 896. * u && crate::timeline_tools::selection(s).is_none();
    let mut midi_info = None;
    if w >= 820. * u {
        // A destination change is local UI state and does not advance the
        // document revision. Capture even the implicit first-track choice.
        let choice = a.groove_track;
        let targets: Vec<_> = s
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                rizzdaw_rune::controller::forge::live_midi(t)
                    && t.native_instrument().is_some_and(|v| v.enabled)
                    && !rizz_engine::freeze::is_frozen(t)
            })
            .collect();
        let target = targets
            .iter()
            .find(|(_, t)| Some(t.id()) == a.groove_track)
            .copied()
            .or_else(|| {
                if a.groove_track.is_none() {
                    targets.first().copied()
                } else {
                    None
                }
            });
        let next = targets
            .iter()
            .position(|(i, _)| Some(*i) == target.map(|(lane, _)| lane))
            .map_or(0, |i| i + 1);
        let next = targets
            .get(next)
            .or_else(|| targets.first())
            .map(|(_, t)| t.id());
        let (label, help, info) = if let Some((lane, t)) = target {
            let number = lane + 1;
            let mix = mix_state(s, t);
            (
                format!("MIDI {number:02} · {}", t.name()),
                format!(
                    "MIDI destination: Forge track {number:02}, {} ({mix}). Cycle destinations.",
                    t.name()
                ),
                if w < 1100. * u {
                    format!("16 editable notes → Forge {number:02} · no kit linked")
                } else {
                    format!("16 editable notes → Forge {number:02} ({mix}) · no kit linked")
                },
            )
        } else if next.is_some() {
            (
                "Choose Forge".into(),
                "Previous MIDI destination unavailable. Choose a live Forge track.".into(),
                "Choose a Forge track for editable MIDI · no kit linked".into(),
            )
        } else {
            (
                "Find Forge…".into(),
                "Open Sounds to add a Forge instrument, then reselect the original clip.".into(),
                "MIDI needs a Forge track · Sounds → Add as new track".into(),
            )
        };
        midi_info = Some(info);
        let chooser = binding.clone();
        panel = panel.child(
            p.control_tx("sampler-midi-target", &label, 138., false, move |s, tx| {
                if s.sampler.groove_track != choice || chooser.current(s).is_none() {
                    return;
                }
                if next.is_some() {
                    s.sampler.groove_track = next;
                } else if can_leave_draft(s) {
                    crate::timeline_tools::show(s, crate::timeline_tools::Tool::Sounds);
                    if crate::timeline_tools::sounds_visible(s) {
                        s.sampler.groove_track = None;
                        tx.focus_when_shown("sounds-search", true);
                        s.notice =
                            "Add a Forge track, then reselect the original clip and open Slice"
                                .into();
                    }
                }
            })
            .label(help.clone())
            .help(help)
            .press_on_return()
            .absolute(324. * u, y),
        );
        let kit_owner = kit.then(|| binding.clone());
        let target = target.map(|(_, t)| t.id());
        let rate = audio.sample_rate();
        panel = panel.child(
            hit.scoped("cuts", (choice, target, at), 116., u,
            p.control_tx("sampler-midi-groove", "Cuts → MIDI", 116., false, move |s, tx| {
                if tx.key_repeat() {
                    return;
                }
                let Some(track) = target else {
                    s.notice = "Choose a live Forge track for MIDI first".into();
                    return;
                };
                if s.sampler.groove_track != choice {
                    s.notice = "MIDI destination changed · check the track and try again".into();
                    return;
                }
                if !can_commit(s) {
                    return;
                }
                if !crate::timeline_tools::sampler_visible(s)
                    || s.position != at
                    || s.sampler.boundaries(source) != cuts
                    || binding.current(s).is_none()
                {
                    s.notice = "Stop and recheck the source, cuts and playhead before adding MIDI".into();
                    return;
                }
                let ranges = std::array::from_fn(|i| cuts[i]..cuts[i + 1]);
                let mut take = None;
                s.run(|ctl| {
                    take = Some(ctl.record_sampler_groove(track, at, rate, source.frames, &ranges)?);
                    Ok(())
                });
                if let Some(id) = take {
                    reveal_groove(s, tx, track, id);
                }
            })
            .label("Cuts to MIDI: add 16 editable trigger notes at the playhead using the Forge instrument. Original mix unchanged.")
            .help("Copy cut timing only (C4–D#5). MIDI uses the track instrument. The original can still play alongside it. Solo the MIDI track to hear it alone.")
            .disabled(target.is_none())
            .press_on_return())
            .absolute(468. * u, y),
        );
        if let Some(owner) = kit_owner {
            panel = panel.child(
                p.control_tx(
                    "inline-sampler-kit",
                    "4 × 4 kit",
                    88.,
                    false,
                    move |s, tx| {
                        if !crate::timeline_tools::sampler_visible(s)
                            || owner.current(s).is_none()
                            || s.sampler.boundaries(source) != cuts
                            || s.sampler.pad != hit.pad
                            || !can_leave_draft(s)
                        {
                            return;
                        }
                        s.switch(Page::Sampler);
                        if s.page == Page::Sampler {
                            s.sampler.bank_open = true;
                            tx.focus_when_shown(
                                format!("sampler-bank-pad-{}", s.sampler.pad),
                                true,
                            );
                        }
                    },
                )
                .help("Open these cuts as a temporary pad kit to audition or print audio")
                .press_on_return()
                .absolute(590. * u, y),
            );
        }
    }
    if h >= y + 96. * u {
        panel = panel.child(
            loop_editor::view(s, p, source, &audio, w - 16. * u, h - y - 56. * u)
                .absolute(8. * u, y + 49. * u),
        );
    }
    if h >= y + 50. * u {
        let track = &s.song.doc().tracks()[s.track];
        let (scope, status) = if crate::timeline_tools::selection(s).is_some() {
            ("range", "Range cuts aren’t saved")
        } else {
            ("clip", "Cuts & kit aren’t saved")
        };
        let info = format!(
            "Original {scope} · track {:02} {} · pad {:02}",
            s.track + 1,
            mix_state(s, track),
            a.pad + 1
        );
        let line = y + 33. * u;
        // Keep the exact, keyboard-editable frame fields above their time
        // equivalents, without taking height from the waveform or loop editor.
        let rate = audio.sample_rate();
        let start = native_time(cuts[a.pad], rate);
        let end = native_time(cuts[a.pad + 1], rate);
        let full = w >= 1000. * u;
        let source_x = if full { 276. } else { 168. } * u;
        let timing = if full {
            format!("Frames at {rate} Hz · {start} – {end}")
        } else {
            format!("{start} – {end}")
        };
        panel = panel.child(
            p.label(timing, 11., 650., p.ink)
                .key("inline-sampler-cut-time")
                .w(source_x - 16. * u)
                .truncate()
                .help(format!("From the start of the {scope} at {rate} Hz: Start {start} (frame {}), End {end} (frame {}, exclusive).", cuts[a.pad], cuts[a.pad + 1]))
                .absolute(8. * u, line),
        );
        let midi_x = source_x + 228. * u;
        let place_x = if midi_info.is_some() { w - 142. * u } else { w };
        let status_x = place_x - 134. * u;
        let source_end = if midi_info.is_some() {
            midi_x
        } else {
            status_x
        };
        if source_end >= source_x + 60. * u {
            panel = panel.child(
                p.label(&info, 11., 650., p.accent)
                    .key("inline-sampler-source")
                    .w(source_end - source_x - 8. * u)
                    .truncate()
                    .help(format!("{info} · {} · {} frames before fades, gain and effects. Printing and MIDI leave this clip and its mix unchanged.", track.name(), source.frames))
                    .absolute(source_x, line),
            );
        }
        panel = panel.child(
            p.label(status, 11., 650., p.ink)
                .key("inline-sampler-persistence")
                .w(128. * u)
                .truncate()
                .help("One temporary cut draft. Save the song after placing audio or adding MIDI to keep those clips. MIDI copies timing only. Clear the ruler range to open the whole-clip kit.")
                .absolute(status_x, line),
        );
        if let Some(info) = midi_info {
            panel = panel.child(
                p.label(&info, 11., 650., p.tokens.tracks[1])
                    .key("sampler-midi-result")
                    .w(status_x - midi_x - 8. * u)
                    .truncate()
                    .help(info)
                    .absolute(midi_x, line),
            );
            panel = panel.child(
                p.label("Place → one-shot audio", 11., 650., p.ink)
                    .key("inline-sampler-audio")
                    .absolute(place_x, line),
            );
        }
    }
    // Keep the edit row in the existing dock height, including the widths
    // just above the single-row and MIDI destination breakpoints.
    let occupied = if kit {
        678.
    } else if w >= 820. * u {
        584.
    } else if wide {
        310.
    } else {
        8.
    };
    let compact = w < (occupied + 286.) * u;
    let actions = if compact { 124. } else { 194. };
    let place = if compact { 66. } else { 104. };
    let label = if compact { "Place" } else { "Place pad" };
    panel
        .child(
            wave::edits::undo_button(s, p, source, &audio, h - y < 130. * u)
                .absolute(w - (actions + 86.) * u, y),
        )
        .child(
            p.control(
                "inline-sampler-stop",
                if compact { "Stop" } else { "Stop pad" },
                if compact { 52. } else { 84. },
                a.preview.is_some(),
                stop,
            )
            .label("Stop pad")
            .press_on_return()
            .absolute(w - actions * u, y),
        )
        .child(
            hit.scoped("place", (s.track, at), place - 8., u, p.control_tx(
                "inline-sampler-print",
                label,
                place - 8.,
                false,
                move |s, tx| {
                    if tx.key_repeat() {
                        return;
                    }
                    if s.position != at || s.sampler.pad != hit.pad {
                        s.notice =
                            "Check the playhead and selected pad before placing audio".into();
                        return;
                    }
                    let lane = s.track;
                    hit.place(s, Some(lane), at);
                },
            )
            .label("Place pad as one-shot audio at the playhead")
            .help(format!(
                "Print one-shot audio on the source track at tick {at}. Loop previews are excluded."
            ))
            .press_on_return())
            .absolute(w - place * u, y),
        )
}

fn print(s: &mut Studio, draft: PadDrag, single: bool) {
    if !can_commit(s) {
        return;
    }
    let source = draft.source;
    if !draft.current_kit(s) {
        s.notice = "Source or pad changed · check the kit before printing".into();
        return;
    }
    stop(s);
    let mut printed = None;
    let rack = s.sampler.rack();
    let hit = single.then_some(s.sampler.pad);
    let reverse = s.sampler.reverse;
    let cuts = s.sampler.boundaries(source);
    s.run(|ctl| {
        printed = Some(ctl.print_sampler_cuts(source.clip, &rack?, hit, cuts, reverse)?);
        Ok(())
    });
    if let Some(id) = printed
        && let Some(index) = s.song.doc().tracks()[s.track]
            .clips()
            .iter()
            .position(|c| c.id() == id)
    {
        s.select_clip(s.track, index);
        s.switch(Page::Arrange);
        s.seek(s.anchor);
        if s.notice.is_empty() {
            s.notice = format!(
                "Audio print at track {:02} end · original kept",
                s.track + 1
            );
        }
    }
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    // Keep the sixteen hit targets and the five pad controls usable in a small dock.
    let width = w.max(880. * p.scale);
    let height = h.max(410. * p.scale);
    let mut body = view_inner(s, p, width, height).min_w(width).min_h(height);
    if width > w {
        body = rune::row()
            .size(w, height)
            .min_h(height)
            .scroll_x()
            .child(body);
    }
    if height > h {
        body = rune::col()
            .size(w, h)
            .scroll(rune::ScrollSpec::default())
            .child(body);
    }
    body.accepts_payload(|_: &Studio, payload| payload.is::<super::browser::BrowserFileDrag>())
        .on_payload_drop_as(
            |s: &mut Studio,
             drag: &super::browser::BrowserFileDrag,
             _point: rune::PointerEvent,
             tx: &mut rune::Tx| {
                let tick = s.position;
                let track = (!s.song.doc().tracks().is_empty()).then_some(s.track);
                super::browser::start_row_import(
                    s,
                    &drag.path,
                    drag.project,
                    track,
                    tick,
                    super::browser::ImportDestination::Sampler,
                );
                tx.instant();
            },
        )
}

fn view_inner(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let a = &s.sampler;
    let mut panel = el().key("slice-editor").size(w, h).fill(p.panel).child(
        p.label("SLICE SAMPLER", 14., 780., p.accent)
            .absolute(20. * u, 14. * u),
    );
    let Some((track, clip)) = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .and_then(|t| t.clips().get(s.clip).map(|c| (t, c)))
    else {
        return panel.child(
            p.label(
                "Select an audio clip in Arrange to map its slices.",
                16.,
                600.,
                p.dim,
            )
            .absolute(20. * u, 76. * u),
        );
    };
    let id = clip.id();
    let name = format!("Source: {}", clip.name());
    panel = panel.child(
        p.label(&name, 14., 650., p.ink)
            .key("sampler-source-clip")
            .w(w - 786. * u)
            .truncate()
            .help(format!(
                "{name} · track {:02} {} · {}",
                s.track + 1,
                track.name(),
                mix_state(s, track)
            ))
            .absolute(344. * u, 14. * u),
    );
    let (audio, range) = match s.song.ctl.sampler_region(id) {
        Ok(region) => region,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 15., 650., p.dim)
                    .absolute(20. * u, 76. * u),
            );
        }
    };
    let frames = range.len();
    let source = Source {
        clip: id,
        media: clip.media(),
        offset: range.start,
        frames,
    };
    let cuts = a.boundaries(source);
    let pad = a.pad;
    let rate = audio.sample_rate();
    let pitch = (w - 36. * u) / 16.;
    // Grow the gutters gradually so the bank never shrinks as the dock grows.
    let extra = ((h / u - 410.) / 210.).clamp(0., 1.);
    let edit_y = h - (210. + 40. * extra) * u;
    let slider_y = edit_y + (33. + 13. * extra) * u;
    let choices_y = slider_y + (40. + 6. * extra) * u;
    let steps_y = choices_y + (33. + 3. * extra) * u;
    let print_y = steps_y + (71. + 8. * extra) * u;
    let y = edit_y - 36. * u;
    let wave_h = y - 54. * u;
    panel = panel.child(pads::switcher(s, p).absolute(152. * u, 8. * u));
    if a.bank_open {
        panel = panel
            .child(
                pads::bank(s, p, source, &audio, w - 40. * u, edit_y - 52. * u)
                    .absolute(20. * u, 44. * u),
            )
            .child(
                p.control(
                    "sampler-bank-stop",
                    "Stop pad",
                    78.,
                    a.bank_preview.is_some(),
                    stop,
                )
                .label("Stop pad audition")
                .press_on_return()
                .absolute(w - 220. * u, 8. * u),
            );
    }
    let nudge = frame_count(a.nudge);
    let nudge_time = native_time(a.nudge, rate);
    let owner = wave::Binding::capture(s, source, &audio);
    panel = wave::edits::edges(panel, s, p, source, &audio, edit_y, true);
    let compact = w < 952. * u;
    panel = panel
        .child(
            p.control("sampler-nudge", &format!("Shift: {} fr", a.nudge), 112., false, |s| {
                s.sampler.nudge = match s.sampler.nudge {
                    1 => 128,
                    128 => 1024,
                    _ => 1,
                };
            })
            .help(format!(
                "Shift + arrows on Start or End: {nudge} ({nudge_time} at {rate} Hz). Cycle 1, 128 or 1024 frames."
            ))
            .press_on_return()
            .absolute(398. * u, edit_y),
        )
        .child(wave::grid_buttons(s, p, &owner, true, compact).absolute(520. * u, edit_y))
        .child(
            wave::edits::undo_button(s, p, source, &audio, false)
                .absolute(if compact { 664. } else { 734. } * u, edit_y),
        )
        .child(
            p.control(
                "sampler-reverse-pad",
                "Reverse pad",
                112.,
                a.reverse[pad],
                move |s| s.sampler.reverse[pad] = !s.sampler.reverse[pad],
            )
            .press_on_return()
            .absolute(w - 132. * u, edit_y),
        );
    let duration = native_time(cuts[pad + 1] - cuts[pad], rate);
    if w >= 1090. * u {
        panel = panel.child(
            p.label(format!("Pad {:02} · {duration}", pad + 1), 12., 650., p.dim)
                .w(w - 964. * u)
                .truncate()
                .absolute(824. * u, edit_y + 6. * u),
        );
    }
    panel = panel
        .child(
            p.label(
                format!("PRE-GAIN · {} · {rate} Hz", native_time(frames, rate)),
                12.,
                650.,
                p.dim,
            )
            .key("sampler-source-time")
            .w(202. * u)
            .truncate()
            .absolute(w - 430. * u, 15. * u),
        )
        .child(
            p.control(
                "sampler-reverse",
                "Reverse all",
                114.,
                a.reverse.iter().all(|&r| r),
                |s| {
                    let reverse = !s.sampler.reverse.iter().all(|&r| r);
                    s.sampler.reverse.fill(reverse);
                },
            )
            .press_on_return()
            .absolute(w - 134. * u, 8. * u),
        );

    for beat in 0..4 {
        let x = 20. * u + beat as f32 * pitch * 4.;
        panel = panel.child(
            el().size(4. * pitch - 4. * u, 64. * u)
                .radius(5. * u)
                .fill(if beat % 2 == 0 {
                    p.bg
                } else {
                    p.bg.mix(p.accent, 0.07)
                })
                .absolute(x, steps_y),
        );
    }
    if !a.bank_open {
        for i in 0..16 {
            let x = 20. * u + i as f32 * pitch;
            let active = i == a.pad;
            let color = if active { p.accent } else { p.dim };
            let wave = pads::thumbnail(
                &audio,
                range.start + cuts[i]..range.start + cuts[i + 1],
                a.reverse[i],
                24,
                color,
            );
            let width = pitch - 4. * u;
            let binding = owner.clone();
            // The interactive shell spans the full column pitch — gaps included —
            // so a press aimed at a slice edge never falls into a dead zone. The
            // waveform visual keeps its inset width inside.
            let help = format!(
                "Slice {:02}. Select the pad or drag an edge to move its cut.",
                i + 1
            );
            panel = panel
                .child(
                    el().size(pitch, wave_h)
                        .key(format!("sampler-wave-{i}"))
                        .help(help)
                        .absolute(x, 44. * u)
                        .child(
                            el().size(width, wave_h)
                                .fill(if active {
                                    p.bg.mix(p.accent, 0.14)
                                } else {
                                    p.bg
                                })
                                .child(canvas(wave).size(width, wave_h)),
                        )
                        .on_drag(move |s: &mut Studio, d, tx| {
                            tx.instant();
                            wave::strip_drag(s, &binding, d, i, u);
                        }),
                )
                .child(
                    p.control(
                        &format!("sampler-pad-{i}"),
                        &format!("{}{:02}", if a.reverse[i] { "← " } else { "" }, i + 1),
                        width / u,
                        active,
                        move |s| s.sampler.pad = i,
                    )
                    .help("Select this slice. Switch to the 4 × 4 kit to audition.")
                    .press_on_return()
                    .absolute(x, y),
                );
        }
        panel = panel.child(
            wave::strip_feedback(s, p, source, rate, pitch * 16., wave_h)
                .absolute(20. * u, 44. * u),
        );
    }
    for i in 0..16 {
        let x = 20. * u + i as f32 * pitch;
        let width = pitch - 4. * u;
        panel = panel
            .child(
                p.label(
                    format!("{:02}", i + 1),
                    12.,
                    650.,
                    if i % 4 == 0 { p.accent } else { p.dim },
                )
                .absolute(x + 4. * u, steps_y + 3. * u),
            )
            .child(
                p.control(
                    &format!("sampler-step-{i}"),
                    &a.steps[i].map_or_else(
                        || "–".into(),
                        |v| {
                            if v.repeats == 1 {
                                format!("{:02}", v.pad + 1)
                            } else {
                                format!("{:02} ×{}", v.pad + 1, v.repeats)
                            }
                        },
                    ),
                    width / u,
                    a.steps[i].is_some_and(|v| v.pad == pad),
                    move |s| s.sampler.place(i),
                )
                .press_on_return()
                .absolute(x, steps_y + 26. * u),
            );
        if let Some(hit) = a.steps[i] {
            panel = panel.child(
                el().size(width * f32::from(hit.velocity) / 127., 3. * u)
                    .fill(p.accent)
                    .absolute(x, steps_y + 57. * u),
            );
        }
    }
    panel = panel.child(
        p.label(format!("PAD {:02}", pad + 1), 13., 750., p.accent)
            .help(format!("{duration} before tuning"))
            .absolute(20. * u, slider_y + 10. * u),
    );
    let values = [
        format!("Pitch {:+} st", a.pitch[pad]),
        format!("Gain {:+} dB", a.gain[pad]),
        if a.decay[pad] == 0 {
            "Decay · full tail".into()
        } else {
            format!("Decay {} ms", a.decay[pad])
        },
        format!("Bar swing {}%", a.swing),
        format!("Attack {} ms", a.attack[pad]),
    ];
    let cell = (w / u - 110.) / values.len() as f32;
    let rail = (cell - 20.) * u;
    for (k, label) in values.iter().enumerate() {
        let (value, lo, hi, step) = a.control(pad, k);
        let x = (110. + k as f32 * cell) * u;
        let ratio = (value - lo) as f32 / (hi - lo) as f32;
        let zero = (-lo) as f32 / (hi - lo) as f32;
        let active = a
            .control_drag
            .as_ref()
            .is_some_and(|g| g.index == k && g.pad == pad);
        let ink = if active { p.accent } else { p.ink };
        let binding = owner.clone();
        let edit = move |s: &mut Studio, target| {
            if s.sampler.pad == pad
                && s.sampler.control(pad, k).0 == value
                && !wave::edits::busy(s)
                && binding.current(s).is_some()
            {
                s.sampler.set_control(pad, k, target);
            }
        };
        let nudge = edit.clone();
        let limit = edit.clone();
        let binding = owner.clone();
        let to_value = move |v: f64| lo + ((v - lo as f64) / step as f64).round() as i32 * step;
        let mut slider = el()
            .key(format!("sampler-slider-{k}"))
            .role("slider")
            .label(if k == 3 { label.clone() } else { format!("Pad {:02} {label}", pad + 1) })
            .cursor(rune::Cursor::ResizeEw)
            .hover_fill(p.bg.mix(p.accent, 0.07))
            .radius(4. * u)
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .size(rail, 36. * u)
            .range_value(value as f64, lo as f64, hi as f64)
            .range_step(step as f64)
            .help("Click the rail to set a value, or drag the readout to adjust. Hold Shift for fine adjustments. Escape cancels. Arrows step; Home and End set limits.")
            .child(
                p.label(label, 12., 650., ink)
                    .key(format!("sampler-value-{k}"))
                    .w(rail)
                    .truncate()
                    .absolute(0., 0.),
            )
            .child(el().size(rail, 4. * u).fill(p.grid).absolute(0., 24. * u))
            .child(
                el().size(rail * (ratio - zero).abs(), 4. * u)
                    .fill(p.accent)
                    .absolute(rail * zero.min(ratio), 24. * u),
            );
        if lo < 0 {
            slider = slider.child(
                el().size(u, 12. * u)
                    .fill(p.ink)
                    .absolute(rail * zero, 20. * u),
            );
        }
        panel = panel.child(
            slider
                .child(
                    el().size(8. * u, 12. * u)
                        .radius(3. * u)
                        .fill(ink)
                        .absolute((rail - 8. * u) * ratio, 20. * u),
                )
                .on_step(move |s: &mut Studio, d, _| {
                    nudge(s, value.saturating_add((d as i32).saturating_mul(step)))
                })
                .on_step_limit(move |s: &mut Studio, end, _| limit(s, if end { hi } else { lo }))
                .on_set_value(move |s: &mut Studio, v, _| {
                    if v.is_finite() {
                        edit(s, to_value(v.clamp(lo as f64, hi as f64)));
                    }
                })
                .on_drag(move |s: &mut Studio, d, tx| {
                    let fine = tx.mods().shift;
                    if d.phase == rune::Phase::Down {
                        if wave::edits::busy(s)
                            || binding.current(s).is_none()
                            || s.sampler.pad != pad
                            || s.sampler.control(pad, k).0 != value
                        {
                            return;
                        }
                        tx.focus(format!("sampler-slider-{k}"), true);
                        s.sampler.control_drag = Some(ControlDrag {
                            owner: binding.clone(),
                            pad,
                            index: k,
                            before: value,
                            last: value,
                            relative: (d.y < 16. * u || fine).then(|| {
                                crate::precision::Drag::new(
                                    f64::from(value - lo) / f64::from(hi - lo),
                                    180.,
                                )
                            }),
                        });
                    }
                    let Some(mut g) = s.sampler.control_drag.take() else {
                        return;
                    };
                    tx.instant();
                    if !g.owner.same_session(s) || s.sampler.control(g.pad, g.index).0 != g.last {
                        return;
                    }
                    if d.cancelled()
                        || g.owner.current(s).is_none()
                        || s.sampler.pad != g.pad
                        || g.index != k
                    {
                        s.sampler.set_control(g.pad, g.index, g.before);
                        return;
                    }
                    let pos = if let Some(drag) = &mut g.relative {
                        drag.sample(d.dx, d.dy, fine)
                    } else {
                        Some(f64::from((d.x / d.w).clamp(0., 1.)))
                    };
                    if let Some(pos) = pos.filter(|v| v.is_finite()) {
                        g.last = to_value(lo as f64 + (hi - lo) as f64 * pos);
                        s.sampler.set_control(g.pad, k, g.last);
                    }
                    if d.phase != rune::Phase::Up {
                        s.sampler.control_drag = Some(g);
                    }
                })
                .absolute(x, slider_y),
        );
    }
    let left = (w / u - 744.).min(244.);
    let hint = if left < 226. {
        "Edit steps"
    } else {
        "Tap to place · repeat to clear"
    };
    panel = panel.child(
        p.label(hint, 13., 650., p.dim)
            .absolute(20. * u, choices_y + 6. * u),
    );
    for (j, (title, current, choices)) in [
        ("Velocity", a.velocity, [32, 64, 96, 127]),
        ("Repeats", a.repeats, [1, 2, 3, 4]),
    ]
    .into_iter()
    .enumerate()
    {
        let x = left + j as f32 * 226.;
        panel = panel.child(
            p.label(title, 12., 650., p.dim)
                .absolute(x * u, choices_y + 7. * u),
        );
        for (i, n) in choices.into_iter().enumerate() {
            let selected = current == n;
            let caption = if j == 0 {
                n.to_string()
            } else {
                format!("×{n}")
            };
            let help = if j == 0 {
                "Sets pad audition velocity and the next step. Print pad uses full velocity."
            } else {
                "Sets repeats for the next step. Tap the same hit again to clear it."
            };
            panel = panel.child(
                p.control(
                    &format!("sampler-choice-{j}-{n}"),
                    &caption,
                    36.,
                    selected,
                    move |s| {
                        if j == 0 {
                            s.sampler.velocity = n;
                        } else {
                            s.sampler.repeats = n;
                        }
                    },
                )
                .label(format!(
                    "{title} {n}{}",
                    if selected { ", selected" } else { "" }
                ))
                .help(help)
                .press_on_return()
                .absolute((x + 58. + i as f32 * 39.) * u, choices_y),
            );
        }
    }
    let draft = PadDrag::capture(s, source, pad);
    // A ruler range only applies in Arrange. Never offer to send the whole
    // clip's cuts while the destination editor would actually use a subset.
    let setup = crate::timeline_tools::selection(s).is_none() && !s.layout.float_editor;
    if setup {
        panel = panel.child(
            p.control_tx("sampler-midi-setup", "MIDI setup…", 112., false, move |s, tx| {
                if s.layout.float_editor
                    || crate::timeline_tools::selection(s).is_some()
                    || !draft.current_kit(s)
                    || !can_leave_draft(s)
                {
                    return;
                }
                stop(s);
                s.switch(Page::Arrange);
                crate::timeline_tools::show(s, crate::timeline_tools::Tool::Sampler);
                if crate::timeline_tools::sampler_visible(s) {
                    tx.focus_when_shown("sampler-midi-target", true);
                }
            })
            .help("Choose a Forge track in Arrange. Cuts → MIDI copies timing only; the kit and step pattern stay here.")
            .press_on_return()
            .absolute(w - 400. * u, print_y),
        );
    }
    let footer_width = w - (if setup { 428. } else { 300. }) * u;
    panel
        .child(
            p.control("sampler-sequence", "In order", 88., false, |s| {
                s.sampler.steps = ordered()
            })
            .press_on_return()
            .absolute(w - 298. * u, choices_y),
        )
        .child(
            p.control("sampler-flip", "Flip order", 88., false, |s| {
                s.sampler.steps.reverse()
            })
            .press_on_return()
            .absolute(w - 202. * u, choices_y),
        )
        .child(
            p.control("sampler-clear", "Clear", 78., false, |s| {
                s.sampler.steps.fill(None)
            })
            .press_on_return()
            .absolute(w - 106. * u, choices_y),
        )
        .child(
            p.label(
                "Cuts & kit aren’t saved · Print adds audio at track end · original kept",
                12.,
                600.,
                p.ink,
            )
            .key("sampler-kit-result")
            .w(footer_width)
            .truncate()
            .absolute(20. * u, print_y - 2. * u),
        )
        .child(
            p.label(
                "Arrange → Slice: Cuts → MIDI copies timing to Forge. No kit is linked.",
                11.,
                550.,
                p.dim,
            )
            .key("sampler-kit-midi")
            .w(footer_width)
            .truncate()
            .absolute(20. * u, print_y + 14. * u),
        )
        .child(
            draft
                .scoped(
                    "print-pad",
                    s.track,
                    112.,
                    u,
                    p.control("sampler-print-pad", "Print pad", 112., false, move |s| {
                        print(s, draft, true)
                    })
                    .help("Append the selected pad as audio at full velocity.")
                    .press_on_return(),
                )
                .absolute(w - 272. * u, print_y),
        )
        .child(
            draft
                .scoped(
                    "print-bar",
                    s.track,
                    130.,
                    u,
                    p.control("sampler-print-bar", "Print bar", 130., true, move |s| {
                        print(s, draft, false)
                    })
                    .help("Append one bar of audio using the step velocities, repeats and swing.")
                    .press_on_return(),
                )
                .absolute(w - 150. * u, print_y),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_time_uses_source_rate_and_preserves_submillisecond_values() {
        assert_eq!(native_time(60_000, 48_000), "1.250 s");
        assert_eq!(native_time(72_000, 48_000), "1.500 s");
        assert_eq!(native_time(1_678, 48_000), "34.958 ms");
        assert_eq!(native_time(9_733, 48_000), "202.771 ms");
        assert_eq!(native_time(685, 48_000), "14.271 ms");
        assert_eq!(native_time(441, 44_100), "10.000 ms");
        assert_eq!(native_time(1, 192_000), "0.005 ms");
        assert_eq!(native_time(3_000_000, 8_000), "375.000 s");
        assert_eq!(native_time(1, 0), "—");
    }

    #[test]
    fn mounted_cut_and_loop_times_follow_native_frame_edits_at_both_sizes() -> anyhow::Result<()> {
        fn caption(rt: &Runtime<Studio>, key: &str) -> String {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .and_then(|e| e.text)
                .unwrap_or_else(|| panic!("missing time readout: {key}"))
        }
        fn step(rt: &mut Runtime<Studio>, key: &'static str) {
            rt.update(|_, tx| tx.focus(key, true));
            rt.frame(0.016);
            let event = rune::KeyEvent::from(rune::Key::Right);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        }
        fn before_next(rt: &Runtime<Studio>, label: &str, next: &str) {
            let [x, _, width, _] = rt.presented(label).unwrap().0;
            assert!(
                width > 0. && x + width <= rt.presented(next).unwrap().0[0],
                "{label} overlaps {next}"
            );
        }

        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut s) = wave::journey::fixture()?;
            let before = s.song.doc().clone();
            // The clip starts 3,200 frames into a 32 kHz file. Cuts count
            // from the trim; loop coordinates restart at the chosen cut.
            s.sampler.pad = 5;
            crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sampler);
            let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
            rt.frame(0.);
            rt.settle_all();
            assert!(
                caption(&rt, "inline-sampler-wave-time")
                    .contains("900.000 ms · 28800 frames at 32000 Hz")
            );
            assert_eq!(
                caption(&rt, "inline-sampler-cut-time"),
                "Frames at 32000 Hz · 281.250 ms – 337.500 ms"
            );
            before_next(&rt, "inline-sampler-cut-time", "inline-sampler-source");
            before_next(&rt, "inline-sampler-wave-time", "inline-sampler-detect");
            step(&mut rt, "inline-sampler-start");
            assert!(caption(&rt, "inline-sampler-cut-time").contains("281.281 ms"));
            rt.click("inline-sampler-loop");
            rt.frame(0.016);
            rt.settle_all();
            assert_eq!(caption(&rt, "loop-in-time"), "In 0.000 ms · 0 frames");
            assert_eq!(caption(&rt, "loop-out-time"), "Out 56.219 ms · 1799 frames");
            step(&mut rt, "loop-fade");
            assert_eq!(
                caption(&rt, "loop-fade-time"),
                "Xfade 0.031 ms · 1 frame per side"
            );
            before_next(&rt, "loop-in-time", "loop-out");
            before_next(&rt, "loop-out-time", "loop-fade");
            rt.click("inline-sampler-kit");
            rt.frame(0.016);
            rt.settle_all();
            assert_eq!(
                caption(&rt, "sampler-source-time"),
                "PRE-GAIN · 900.000 ms · 32000 Hz"
            );
            assert_eq!(caption(&rt, "sampler-cut-time-0"), "Start 281.281 ms");
            assert_eq!(caption(&rt, "sampler-cut-frames-0"), "9001 frames");
            assert_eq!(caption(&rt, "sampler-cut-time-1"), "End 337.500 ms");
            assert_eq!(caption(&rt, "sampler-cut-frames-1"), "10800 frames");
            for (edge, next) in ["sampler-end", "sampler-nudge"].into_iter().enumerate() {
                before_next(&rt, &format!("sampler-cut-time-{edge}"), next);
                before_next(&rt, &format!("sampler-cut-frames-{edge}"), next);
            }
            assert!(rt.state.null && rt.state.sampler.pending.is_none());
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn nearest_edge_only_grabs_within_tolerance_of_a_column_boundary() {
        let width = 1600.;
        let pitch = width / 16.;
        assert_eq!(nearest_edge(width, 0., 7.), Some(0));
        assert_eq!(nearest_edge(width, width, 7.), Some(16));
        assert_eq!(nearest_edge(width, 5. * pitch + 6.9, 7.), Some(5));
        assert_eq!(nearest_edge(width, 5. * pitch - 6.9, 7.), Some(5));
        assert_eq!(nearest_edge(width, 5. * pitch + 7.1, 7.), None);
        assert_eq!(
            nearest_edge(width, 4.5 * pitch, 7.),
            None,
            "mid-column is empty"
        );
    }

    #[test]
    fn clamp_cut_keeps_one_frame_inside_neighbors_and_trims_the_region() {
        let cuts: [usize; 17] = std::array::from_fn(|i| i * 100);
        assert_eq!(clamp_cut(&cuts, 1600, 5, 610), 599, "next cut minus one");
        assert_eq!(clamp_cut(&cuts, 1600, 5, 390), 401, "previous cut plus one");
        assert_eq!(clamp_cut(&cuts, 1600, 0, 0), 0);
        assert_eq!(clamp_cut(&cuts, 1600, 16, 9999), 1600, "region end");
        assert_eq!(clamp_cut(&cuts, 1600, 5, 550), 550, "free inside the span");
    }

    #[test]
    fn attack_snap_uses_right_channel_and_leaves_quiet_edges_on_grid() {
        let left = vec![0.; 16000];
        let mut right = left.clone();
        right[1111..1211].fill(0.5);
        let grid = std::array::from_fn(|i| i * 1000);
        let snapped = snap_attacks(&left, &right, 48000, grid);
        assert_eq!(snapped[1], 1111);
        assert_eq!(snapped[2..], grid[2..]);
    }

    #[test]
    fn manual_edits_cannot_cross_neighbors_or_follow_a_retrim() {
        let source = Source {
            clip: ClipId::new(),
            media: MediaId::new(),
            offset: 0,
            frames: 1600,
        };
        let mut draft = State::default();
        draft.move_cut(source, 1, true);
        assert_eq!(draft.boundaries(source)[1], 199);
        draft.move_cut(source, 2, false);
        assert_eq!(draft.boundaries(source)[2], 200);
        assert_eq!(
            draft.boundaries(Source {
                offset: 1,
                ..source
            })[1],
            100
        );
    }

    #[test]
    fn changing_a_strike_updates_expression_and_flip_moves_it_with_the_note() -> anyhow::Result<()>
    {
        let mut draft = State {
            velocity: 64,
            repeats: 3,
            ..Default::default()
        };
        draft.place(0);
        draft.steps.reverse();
        let rack = draft.rack()?;
        rack.validate().map_err(anyhow::Error::msg)?;
        assert_eq!(rack.pads[0].steps[15], 64);
        assert_eq!(rack.pads[0].expression[0].ratchets[15], 3);
        assert_eq!(rack.pads[0].steps[0], 0);
        draft.place(15);
        assert!(draft.steps[15].is_none());
        Ok(())
    }

    #[test]
    fn placing_replaces_and_toggling_clears_without_retuning_other_slices() -> anyhow::Result<()> {
        let mut draft = State {
            pad: 15,
            ..Default::default()
        };
        draft.pitch[15] = -12;
        draft.attack[15] = 50;
        draft.place(0);
        let rack = draft.rack()?;
        rack.validate().map_err(anyhow::Error::msg)?;
        assert_eq!(rack.pads[0].steps[0], 0);
        assert_eq!(rack.pads[0].pitch, 0);
        assert_eq!(rack.pads[15].steps[0], 127);
        assert_eq!(rack.pads[15].sound, "slice:16");
        assert_eq!(rack.pads[15].pitch, -12);
        assert_eq!(rack.pads[15].attack_ms, 50);
        draft.place(0);
        assert!(draft.rack()?.pads.iter().all(|pad| pad.steps[0] == 0));
        Ok(())
    }

    use rune::{Cx, Env, Runtime};
    use std::path::Path;

    fn studio_runtime() -> anyhow::Result<Runtime<Studio>> {
        sized_runtime::<1100, 620>()
    }

    fn sized_runtime<const W: usize, const H: usize>() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let song = crate::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, W as f32, H as f32, 1.);
                view(s, &p, W as f32, H as f32)
            },
            (W as f32, H as f32),
            Env::new(true, 1.),
        ))
    }

    fn select_audio_clip(s: &mut Studio) -> bool {
        for (ti, track) in s.song.doc().tracks().iter().enumerate() {
            for (ci, clip) in track.clips().iter().enumerate() {
                if s.song.ctl.sampler_region(clip.id()).is_ok() {
                    s.select_clip(ti, ci);
                    return true;
                }
            }
        }
        false
    }

    fn wave_rect(rt: &Runtime<Studio>, i: usize) -> [f32; 4] {
        let key = format!("sampler-wave-{i}");
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .unwrap_or_else(|| panic!("wave column {i}"))
            .rect
    }

    fn source(s: &Studio) -> anyhow::Result<Source> {
        let clip = &s.song.doc().tracks()[s.track].clips()[s.clip];
        let (_, range) = s.song.ctl.sampler_region(clip.id())?;
        Ok(Source {
            clip: clip.id(),
            media: clip.media(),
            offset: range.start,
            frames: range.len(),
        })
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_edges_pointer_and_tab() -> anyhow::Result<()> {
        use crate::journey::compact::{WINDOWS, press, settle, tab, wheel};
        for keyboard in [false, true] {
            for (size, scale) in WINDOWS {
                let (_dir, mut s) = wave::journey::fixture()?;
                s.switch(Page::Sampler);
                let doc = s.song.doc().clone();
                let depth = s.song.ctl.undo_stack().undo_len();
                let mut rt = crate::journey::compact::mount(s, size, scale);
                settle(&mut rt);
                let activate = |rt: &mut Runtime<Studio>, name| {
                    if keyboard {
                        tab(rt, name);
                        let event = rune::KeyEvent::from(rune::Key::Enter);
                        rt.key(event.clone());
                        rt.key_up(event);
                        settle(rt);
                    } else {
                        press(rt, name);
                    }
                };
                if !keyboard {
                    wheel(&mut rt, 200., 200., -180., 0.);
                }
                activate(&mut rt, "sampler-pad-15");
                assert_eq!(rt.state.sampler.pad, 15);
                activate(&mut rt, "sampler-reverse-pad");
                assert!(rt.state.sampler.reverse[15] && !rt.state.sampler.reverse[14]);
                activate(&mut rt, "sampler-reverse");
                assert!(rt.state.sampler.reverse.iter().all(|v| *v));
                if !keyboard {
                    wheel(&mut rt, 200., 200., 0., -200.);
                }
                activate(&mut rt, "sampler-flip");
                assert_eq!(rt.state.sampler.steps[0].unwrap().pad, 15);
                activate(&mut rt, "sampler-sequence");
                assert_eq!(rt.state.sampler.steps[0].unwrap().pad, 0);
                activate(&mut rt, "sampler-clear");
                assert!(rt.state.sampler.steps.iter().all(Option::is_none));
                activate(&mut rt, "sampler-step-15");
                assert_eq!(rt.state.sampler.steps[15].unwrap().pad, 15);
                assert!(rt.state.sampler.steps[..15].iter().all(Option::is_none));
                if keyboard {
                    tab(&mut rt, "sampler-print-bar");
                    let esc = rune::KeyEvent::from(rune::Key::Escape);
                    rt.key(esc.clone());
                    rt.key_up(esc);
                    settle(&mut rt);
                    assert_eq!(rt.state.sampler.pad, 15);
                    assert!(rt.state.page == Page::Arrange);
                    rt.state.switch(Page::Sampler);
                    settle(&mut rt);
                }
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                // 32 kHz at 120 BPM: two seconds per bar, 28,800 trimmed
                // frames divided evenly among sixteen pads.
                for (name, frames) in [("sampler-print-bar", 64_000), ("sampler-print-pad", 1800)] {
                    if name == "sampler-print-pad" {
                        rt.state.song.reindex();
                        rt.state.select_clip(0, 0);
                        rt.state.switch(Page::Sampler);
                        settle(&mut rt);
                        if !keyboard {
                            wheel(&mut rt, 200., 200., -180., 0.);
                            wheel(&mut rt, 200., 200., 0., -200.);
                        }
                    }
                    activate(&mut rt, name);
                    assert_eq!(
                        rt.state.song.doc().tracks()[0].clips().len(),
                        2,
                        "{}",
                        rt.state.notice
                    );
                    let clips = rt.state.song.doc().tracks()[0].clips();
                    assert_eq!(rt.state.selected().unwrap().id(), clips[1].id());
                    assert_ne!(clips[1].media(), clips[0].media());
                    let pcm = rt.state.song.ctl.native_audio(clips[1].media()).unwrap();
                    assert_eq!(pcm.frames(), frames, "{name}");
                    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                    assert!(rt.state.song.ctl.undo()?);
                    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bank_plays_and_shares_the_strip_draft_at_both_heights() -> anyhow::Result<()> {
        for build in [sized_runtime::<1024, 418>, sized_runtime::<1440, 742>] {
            let mut rt = build()?;
            assert!(select_audio_clip(&mut rt.state));
            rt.state.switch(Page::Sampler);
            let before = rt.state.song.doc().clone();
            let src = source(&rt.state)?;
            rt.frame(0.);
            rt.click("sampler-pad-5");
            rt.frame(0.016);
            rt.click("sampler-start");
            rt.frame(0.016);
            let nudge = rune::KeyEvent {
                key: rune::Key::Right,
                mods: rune::Mods::SHIFT,
            };
            rt.key(nudge.clone());
            rt.key_up(nudge);
            rt.frame(0.016);
            assert_eq!(
                rt.state.sampler.boundaries(src)[5],
                (src.even()[5] + 128).min(src.even()[6] - 1)
            );
            for key in [
                "sampler-reverse-pad",
                "sampler-choice-0-64",
                "sampler-step-0",
                "sampler-view-bank",
            ] {
                rt.click(key);
                rt.frame(0.016);
            }
            let cuts = rt.state.sampler.boundaries(src);
            assert!(rt.find("sampler-wave-5").is_none());
            let (first_x, first_y) = rt.find("sampler-bank-pad-0").unwrap();
            let (last_x, last_y) = rt.find("sampler-bank-pad-15").unwrap();
            assert!(last_x > first_x && last_y > first_y);
            for i in 0..16 {
                let (x, y) = rt.find(&format!("sampler-bank-pad-{i}")).unwrap();
                let expected_x = first_x + (i % 4) as f32 * (last_x - first_x) / 3.;
                let expected_y = first_y + (i / 4) as f32 * (last_y - first_y) / 3.;
                assert!((x - expected_x).abs() < 2. && (y - expected_y).abs() < 2.);
            }
            rt.click("sampler-bank-pad-5");
            rt.frame(0.016);
            let draft = &rt.state.sampler;
            assert_eq!(draft.pending.as_ref().unwrap().frames(), cuts[6] - cuts[5]);
            assert!(draft.reverse[5] && draft.bank_preview.is_some());
            rt.click("sampler-bank-stop");
            rt.frame(0.016);
            assert!(rt.state.sampler.pending.is_none());
            rt.click("sampler-bank-pad-15");
            rt.frame(0.016);
            assert_eq!(rt.state.sampler.pad, 15);
            rt.click("sampler-view-strip");
            rt.frame(0.016);
            let draft = &rt.state.sampler;
            assert!(draft.pending.is_none() && draft.bank_preview.is_none());
            assert!(draft.reverse[5] && draft.pad == 15);
            assert_eq!(draft.boundaries(src), cuts);
            let step = draft.steps[0].unwrap();
            assert_eq!((step.pad, step.velocity), (5, 64));
            assert!(rt.find("sampler-wave-15").is_some());
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn bank_velocity_scales_the_render_and_a_stale_hit_is_revoked() -> anyhow::Result<()> {
        let (_dir, mut rt) = wave::journey::mounted::<960, 280>()?;
        let s = &mut rt.state;
        s.switch(Page::Sampler);
        s.sampler.bank_open = true;
        let src = source(s)?;
        audition(s, src, 0);
        let full = s.sampler.pending.clone().unwrap();
        assert!(full.channel(0)[900] > 0.);
        s.sampler.velocity = 32;
        audition(s, src, 0);
        let quiet = s.sampler.pending.as_ref().unwrap();
        assert!((quiet.channel(0)[900] / full.channel(0)[900] - 32. / 127.).abs() < 1e-6);
        let hit = s.sampler.bank_preview.unwrap();
        assert!(pads::current(s, hit));
        s.sampler.move_cut(src, 1, true);
        assert!(!pads::current(s, hit));
        assert!(commit_preview(s, &mut rune::Tx::default(), false));
        assert!(s.sampler.preview.is_none() && s.sampler.bank_preview.is_none());
        Ok(())
    }

    #[test]
    fn cuts_to_midi_rejects_stale_destination_and_queued_play_before_telemetry()
    -> anyhow::Result<()> {
        let (_dir, mut rt) = wave::journey::mounted::<820, 100>()?;
        let first = rt.state.song.ctl.add_live_forge_track("Ballast")?;
        let second = rt.state.song.ctl.add_live_forge_track("Ballast")?;
        // Rebuild the initially targetless control before sending pointer events.
        rt.update(|s, _| {
            s.song.reindex();
            s.position = 15_360;
        });
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let (x, y) = rt.find("sampler-midi-groove").unwrap();
        // Change the destination while the implicit first-track button is
        // still mounted. Neither track should receive this stale activation.
        rt.pointer_down(x, y);
        rt.state.sampler.groove_track = Some(second);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("destination changed"),
            "{}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_down(x, y);
        rt.update(|s, _| s.sampler.groove_track = Some(first));
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(
            Arc::ptr_eq(&before, rt.state.song.doc()),
            "retargeted after redraw"
        );
        rt.update(|s, _| s.sampler.groove_track = Some(second));
        rt.frame(0.016);
        rt.state.song.ctl.play()?;
        assert!(rt.state.song.ctl.playback_pending_or_active() && !rt.state.playing);
        rt.click("sampler-midi-groove");
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("Stop and recheck"),
            "{}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        assert!(rt.state.song.doc().track(first).unwrap().clips().is_empty());
        assert!(
            rt.state
                .song
                .doc()
                .track(second)
                .unwrap()
                .clips()
                .is_empty()
        );
        rt.state.song.ctl.stop()?;
        Ok(())
    }

    #[test]
    fn cuts_to_midi_uses_current_forge_target_and_preserves_native_lead_and_edges()
    -> anyhow::Result<()> {
        let (_dir, mut s) = wave::journey::fixture()?;
        let first = s.song.ctl.add_live_forge_track("Ballast")?;
        let second = s.song.ctl.add_live_forge_track("Ballast")?;
        s.song.reindex();
        let (src, _) = selected_region(&s)?;
        let mut cuts = src.even();
        cuts[..3].copy_from_slice(&[73, 1593, 4703]);
        s.sampler.cuts = Some((src, cuts));
        s.position = 15_360;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("arrange-slice");
        rt.frame(0.25);
        let before = rt.state.song.doc().clone();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("sampler-midi-target");
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.groove_track, Some(second));
        rt.click("sampler-midi-groove");
        rt.frame(0.016);
        rt.settle_all();
        assert!(
            rt.state
                .notice
                .contains("no kit linked · original 01 unmuted"),
            "{}",
            rt.state.notice
        );
        let doc = rt.state.song.doc();
        assert!(doc.track(first).unwrap().clips().is_empty());
        assert_eq!(doc.tracks()[0].clips(), before.tracks()[0].clips());
        let lane = doc.track(second).unwrap();
        let clip = &lane.clips()[0];
        assert_eq!(clip.start().get(), 15_360);
        assert_eq!(rt.state.selected().unwrap().id(), clip.id());
        assert_eq!(rt.state.position, 15_360);
        assert!(rt.state.page == Page::Arrange);
        assert!(!crate::timeline_tools::mounted(&rt.state));
        assert!(rt.find("arrangement").is_some() && rt.find("notes-grid").is_some());
        assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
        let notes = crate::Controller::editable_midi_grid(lane, clip)?.notes;
        assert_eq!(notes.len(), 16);
        // 32 kHz, 120 BPM: the three native edges land at ticks 4, 96, 282.
        assert_eq!(
            (notes[0].key, notes[0].start, notes[0].duration),
            (60, 4, 92)
        );
        assert_eq!(
            (notes[1].key, notes[1].start, notes[1].duration),
            (61, 96, 186)
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo + 1);
        // Edit from the transferred focus, without clicking into the roll.
        let recorded = doc.clone();
        for key in [rune::Key::End, rune::Key::Delete] {
            rt.key(rune::KeyEvent::from(key.clone()));
            rt.key_up(rune::KeyEvent::from(key));
            rt.frame(0.016);
        }
        let edited = rt.state.song.doc().track(second).unwrap();
        let remaining = crate::Controller::editable_midi_grid(edited, &edited.clips()[0])?;
        assert_eq!(remaining.notes, notes[..15]);
        rt.state.undo();
        assert!(Arc::ptr_eq(&recorded, rt.state.song.doc()));
        rt.state.undo();
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn inline_first_click_renders_the_pad_and_stop_cancels_without_printing() -> anyhow::Result<()>
    {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        assert!(select_audio_clip(&mut s));
        let before = s.song.doc().clone();
        let src = source(&s)?;
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                inline_view(s, &p, 800., 80.)
            },
            (800., 80.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("inline-sampler-pad-5");
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.pad, 5);
        let frames = rt.state.sampler.pending.as_ref().unwrap().frames();
        assert_eq!(frames, src.even()[6] - src.even()[5]);
        rt.click("inline-sampler-cut-0-true");
        rt.frame(0.016);
        rt.click("inline-sampler-pad-5");
        rt.frame(0.016);
        assert!(rt.state.sampler.pending.as_ref().unwrap().frames() < frames);
        rt.click("inline-sampler-stop");
        rt.frame(0.016);
        assert!(rt.state.sampler.pending.is_none());
        assert!(rt.state.page == Page::Arrange);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn direct_expression_and_slider_cancel_keep_the_source_untouched() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        assert!(select_audio_clip(&mut rt.state));
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        for key in [
            "sampler-pad-5",
            "sampler-choice-0-64",
            "sampler-choice-1-3",
            "sampler-step-0",
        ] {
            rt.click(key);
            rt.frame(0.016);
        }
        let hit = rt.state.sampler.steps[0].unwrap();
        assert_eq!((hit.pad, hit.velocity, hit.repeats), (5, 64, 3));
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("sampler-slider-2"))
            .unwrap()
            .rect;
        rt.pointer_down(x + w * 0.5, y + h * 0.5);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 1000);
        rt.pointer_move(x + w * 0.75, y + h * 0.5);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 1500);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 0);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn clicking_a_wave_column_selects_its_pad() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        assert!(select_audio_clip(&mut rt.state), "fixture has audio");
        rt.frame(0.0);
        rt.click("sampler-wave-5");
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.pad, 5);
        assert_eq!(
            rt.state.sampler.wave.edge(),
            None,
            "a mid-column press grabs no edge"
        );
        Ok(())
    }

    #[test]
    fn dragging_a_column_edge_moves_the_cut_and_clamps_at_neighbors() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        assert!(select_audio_clip(&mut rt.state), "fixture has audio");
        rt.state.switch(Page::Sampler);
        rt.frame(0.0);
        let src = source(&rt.state)?;
        let even = src.even();
        let [x, y, w, h] = wave_rect(&rt, 4);
        let press = (x + w - 1., y + h / 2.);
        rt.pointer_down(press.0, press.1);
        rt.frame(0.016);
        assert_eq!(
            rt.state.sampler.wave.edge(),
            Some(5),
            "pressing the boundary grabs edge 5"
        );
        assert_eq!(rt.state.sampler.pad, 0, "edge grabs never reselect the pad");
        let marker = rt.presented("sampler-live-marker").unwrap().0[0];
        // Dragging right moves the cut with the pointer.
        rt.pointer_move(press.0 + 40., press.1);
        rt.frame(0.016);
        let moved_marker = rt.presented("sampler-live-marker").unwrap().0[0];
        assert!((moved_marker - marker - 40.).abs() < 2.);
        let moved = rt.state.sampler.boundaries(src)[5];
        assert!(
            moved > even[5],
            "cut follows the drag: {moved} vs {}",
            even[5]
        );
        // Dragging past the next boundary clamps one frame inside it.
        rt.pointer_move(press.0 + 4000., press.1);
        rt.frame(0.016);
        assert_eq!(
            rt.state.sampler.boundaries(src)[5],
            rt.state.sampler.boundaries(src)[6] - 1
        );
        rt.pointer_up(press.0 + 4000., press.1);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.wave.edge(), None, "release frees the edge");
        assert!(
            rt.state.sampler.cuts.is_some(),
            "the trim persists as a draft"
        );
        let trimmed = rt.state.sampler.boundaries(src);
        rt.pointer_down(press.0, press.1);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(src), trimmed);
        rt.pointer_move(press.0 - 30., press.1);
        rt.frame(0.016);
        assert!(rt.state.sampler.boundaries(src)[5] < trimmed[5]);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(src), trimmed);
        rt.click("sampler-undo");
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(src), even);
        Ok(())
    }
}
