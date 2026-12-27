//! Native slice editor. The draft follows selection; printing commits audio.
use super::{Page, Palette, Studio};
use rizz_core::{ClipId, MediaId};
use rizz_engine::rack::Rack;
use rizz_media::DecodedBuffer;
use rizzdaw_rune::controller::browser_preview::Audition;
use rune::{El, Shape, canvas, el};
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

#[cfg(test)]
#[path = "sampler/drop_journey.rs"]
mod drop_journey;
#[path = "sampler/loop_editor.rs"]
mod loop_editor;
#[path = "sampler/wave.rs"]
mod wave;

pub struct State {
    wave: wave::Editor,
    loops: loop_editor::Editor,
    groove_track: Option<rizz_core::TrackId>,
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
    drag_edge: Option<usize>,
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
            drag_edge: None,
            preview: None,
            pending: None,
            output: Audition::default(),
        }
    }
}

impl State {
    fn set_control(&mut self, pad: usize, k: usize, value: i32) {
        if self.pad != pad {
            return;
        }
        match k {
            0 => self.pitch[pad] = value.clamp(-12, 12) as i8,
            1 => self.gain[pad] = value.clamp(-60, 6) as i8,
            2 => self.decay[pad] = value.clamp(0, 2000) as u16,
            3 => self.swing = value.clamp(0, 60) as u8,
            _ => self.attack[pad] = value.clamp(0, 200) as u16,
        }
    }

    fn boundaries(&self, source: Source) -> [usize; 17] {
        self.cuts
            .filter(|(src, _)| *src == source)
            .map_or_else(|| source.even(), |(_, cuts)| cuts)
    }

    fn move_cut(&mut self, source: Source, edge: usize, forward: bool) {
        let mut cuts = self.boundaries(source);
        let target = if forward {
            cuts[edge].saturating_add(self.nudge)
        } else {
            cuts[edge].saturating_sub(self.nudge)
        };
        cuts[edge] = clamp_cut(&cuts, source.frames, edge, target);
        self.cuts = Some((source, cuts));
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
    let ticks = crate::timeline_tools::selection(s).map(|r| r.start..r.end);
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
    let (left, right) = pcm.into_iter().map(|[l, r]| (l, r)).unzip();
    DecodedBuffer::new(vec![left, right], rate).ok_or_else(|| anyhow::anyhow!("Invalid pad audio"))
}

pub(super) fn stop(s: &mut Studio) {
    s.sampler.loops.cancel();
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
    if !allowed
        || cfg!(test)
        || std::env::var_os("RIZZ_TEST_HEADLESS").as_deref() == Some(std::ffi::OsStr::new("1"))
        || s.page != Page::Arrange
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

#[derive(Clone, Copy)]
pub(super) struct PadDrag {
    session: rizz_core::ProjectId,
    revision: u64,
    source: Source,
    pub(super) pad: usize,
    cuts: [usize; 17],
    shape: (i8, u16, u16, i8, bool),
}

impl PadDrag {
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

    pub(super) fn place(&self, s: &mut Studio, lane: Option<usize>, at: i64) {
        let Some(target) = lane
            .and_then(|index| s.song.doc().tracks().get(index))
            .map(|track| track.id())
        else {
            s.notice = "Drop a slice on an existing audio lane".into();
            return;
        };
        if s.playing
            || s.record.active()
            || s.performance_take.active()
            || s.automation.active()
            || crate::forge::pending(s)
        {
            s.notice = "Stop playback and finish the current take or draft first".into();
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
                "Pad {} printed at tick {at} · Undo removes it",
                self.pad + 1
            );
        }
    }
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
                    .w((w - 16. * u).max(0.))
                    .truncate()
                    .absolute(8. * u, 12. * u),
            );
        }
    };
    let a = &s.sampler;
    let wide = w >= 528. * u;
    let columns = if wide { 16 } else { 8 };
    let pitch = (w / u - 12.) / columns as f32;
    for i in 0..16 {
        panel = panel.child(
            p.control(
                &format!("inline-sampler-pad-{i}"),
                &format!("{:02}", i + 1),
                pitch - 4.,
                a.pad == i,
                move |s| audition(s, source, i),
            )
            .label(format!("Play slice {}", i + 1))
            .drag_payload(PadDrag::capture(s, source, i))
            .help("Press to audition or drag to an audio lane to place this pad")
            .press_on_return()
            .absolute(
                (8. + (i % columns) as f32 * pitch) * u,
                (8. + (i / columns) as f32 * 34.) * u,
            ),
        );
    }
    let cuts = a.boundaries(source);
    let y = if wide { 42. } else { 76. } * u;
    for (k, name) in ["Start", "End"].into_iter().enumerate() {
        let edge = a.pad + k;
        let x = 8. + k as f32 * 154.;
        panel = panel.child(
            p.label(format!("{name} {}", cuts[edge]), 12., 650., p.ink)
                .absolute((x + 32.) * u, y + 6. * u),
        );
        for (forward, sign, dx) in [(false, "−", 0.), (true, "+", 120.)] {
            panel = panel.child(
                p.control(
                    &format!("inline-sampler-cut-{k}-{forward}"),
                    sign,
                    28.,
                    false,
                    move |s| s.sampler.move_cut(source, edge, forward),
                )
                .label(format!("{name} {sign} {} frames", a.nudge))
                .press_on_return()
                .absolute((x + dx) * u, y),
            );
        }
    }
    let y = if wide { y } else { y + 34. * u };
    let at = s.position;
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    if w >= 820. * u {
        let targets: Vec<_> = s
            .song
            .doc()
            .tracks()
            .iter()
            .filter(|t| {
                rizzdaw_rune::controller::forge::live_midi(t)
                    && t.native_instrument().is_some_and(|v| v.enabled)
                    && !rizz_engine::freeze::is_frozen(t)
            })
            .collect();
        let target = targets
            .iter()
            .find(|t| Some(t.id()) == a.groove_track)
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
            .position(|t| Some(t.id()) == target.map(|t| t.id()))
            .map_or(0, |i| i + 1);
        let next = targets
            .get(next)
            .or_else(|| targets.first())
            .map(|t| t.id());
        let label = target.map_or("Choose Forge", |t| t.name());
        panel = panel.child(
            p.control(
                "sampler-midi-target",
                &label.chars().take(16).collect::<String>(),
                138.,
                false,
                move |s| {
                    s.sampler.groove_track = next;
                    if next.is_none() {
                        s.notice =
                            "Sounds → Add to Song creates a playable Forge destination".into();
                    }
                },
            )
            .label(format!(
                "MIDI destination: {label}. Choose next live Forge track"
            ))
            .press_on_return()
            .absolute(324. * u, y),
        );
        let target = target.map(|t| t.id());
        let rate = audio.sample_rate();
        panel = panel.child(p.control("sampler-midi-groove","Cuts → MIDI",116.,false,move |s| {
            let Some(track) = target else {s.notice="Choose a live Forge track for MIDI first".into();return};
            if s.playing || s.record.active() || s.performance_take.active() || s.automation.active() || crate::forge::pending(s)
                || !crate::timeline_tools::sampler_visible(s) || s.session_id != session || s.position != at
                || revision != s.song.ctl.document_revision() || s.sampler.boundaries(source)!=cuts
                || !selected_region(s).is_ok_and(|(new,pcm)| new == source && pcm.sample_rate()==rate) {
                s.notice="Stop and recheck the source, cuts and playhead before adding MIDI".into();return;
            }
            let ranges = std::array::from_fn(|i|cuts[i]..cuts[i+1]);
            s.run(|ctl|ctl.record_sampler_groove(track,at,rate,source.frames,&ranges).map(|_|()));
            if s.notice.is_empty(){s.notice="Editable MIDI added · plays Forge, original audio still active".into();}
        }).help("Place the cut timing at the playhead as editable Forge notes. The original audio stays active.").press_on_return().absolute(468.*u,y));
    }
    let info = format!(
        "Raw source · {} frames · before fades, gain and effects",
        source.frames
    );
    if h >= y + 96. * u {
        panel = panel.child(
            loop_editor::view(s, p, source, &audio, w - 16. * u, h - y - 56. * u)
                .absolute(8. * u, y + 49. * u),
        );
    }
    if h >= y + 50. * u {
        panel = panel.child(
            p.label(info, 11., 550., p.dim)
                .w(w - 16. * u)
                .truncate()
                .absolute(8. * u, y + 34. * u),
        );
    }
    panel
        .child(
            p.control(
                "inline-sampler-stop",
                "Stop pad",
                84.,
                a.preview.is_some(),
                stop,
            )
            .press_on_return()
            .absolute(w - 194. * u, y),
        )
        .child(
            p.control("inline-sampler-print", "Place pad", 96., false, move |s| {
                stop(s);
                if s.record.active()
                    || s.performance_take.active()
                    || s.automation.active()
                    || crate::forge::pending(s)
                {
                    s.notice = "Finish the current pass or draft before placing a pad".into();
                } else if s.session_id == session
                    && revision == s.song.ctl.document_revision()
                    && s.position == at
                    && !s.playing
                    && selected_region(s).is_ok_and(|(current, _)| current == source)
                {
                    let rack = s.sampler.rack();
                    let pad = s.sampler.pad;
                    let reverse = s.sampler.reverse;
                    let ticks = crate::timeline_tools::selection(s).map(|r| r.start..r.end);
                    let cuts = s.sampler.boundaries(source);
                    s.run(|ctl| {
                        ctl.place_sampler_cuts(
                            source.clip,
                            &rack?,
                            Some(pad),
                            cuts,
                            reverse,
                            Some((ticks, at)),
                        )
                        .map(|_| ())
                    });
                    if s.notice.is_empty() {
                        s.notice =
                            format!("Pad {} printed at tick {at} · Undo removes it", pad + 1);
                    }
                } else {
                    s.notice = "Stop and check the playhead and source before placing a pad".into();
                }
            })
            .help(format!(
                "Print this pad to the source track at playhead tick {at}"
            ))
            .press_on_return()
            .absolute(w - 104. * u, y),
        )
}

fn print(s: &mut Studio, source: Source, single: bool) {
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
            s.notice = "Sampler print added at track end".into();
        }
    }
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    // Keep the sixteen hit targets and the five pad controls usable in a small dock.
    let width = w.max(1040. * p.scale);
    let height = h.max(460. * p.scale);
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
            .absolute(20. * u, 20. * u),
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
    let name: String = format!("{}   /   {}", track.name(), clip.name())
        .chars()
        .take(40)
        .collect();
    panel = panel.child(p.label(name, 15., 650., p.dim).absolute(176. * u, 19. * u));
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
    let wave_h = h - 364. * u;
    let y = 56. * u + wave_h;
    let edit_y = y + 36. * u;
    for (k, name) in ["Start", "End"].iter().enumerate() {
        let edge = pad + k;
        let x = (20. + k as f32 * 188.) * u;
        panel = panel.child(
            p.label(format!("{name} {}", cuts[edge]), 12., 650., p.dim)
                .absolute(x + 36. * u, edit_y + 6. * u),
        );
        for (forward, sign, offset) in [(false, "−", 0.), (true, "+", 148.)] {
            panel = panel.child(
                p.control(
                    &format!("sampler-cut-{k}-{forward}"),
                    sign,
                    28.,
                    false,
                    move |s| {
                        s.sampler.move_cut(source, edge, forward);
                    },
                )
                .absolute(x + offset * u, edit_y),
            );
        }
    }
    let input = audio.clone();
    let input_range = range.clone();
    panel = panel
        .child(
            p.control(
                "sampler-nudge",
                &format!("± {} frames", a.nudge),
                112.,
                false,
                |s| {
                    s.sampler.nudge = match s.sampler.nudge {
                        1 => 128,
                        128 => 1024,
                        _ => 1,
                    };
                },
            )
            .absolute(398. * u, edit_y),
        )
        .child(
            p.control("sampler-snap", "Snap attacks", 112., false, move |s| {
                let left = &input.channel(0)[input_range.clone()];
                let right = &input.channel(input.num_channels() - 1)[input_range.clone()];
                s.sampler.cuts = Some((source, snap_attacks(left, right, rate, source.even())));
            })
            .absolute(520. * u, edit_y),
        )
        .child(
            p.control("sampler-even", "Even cuts", 90., false, |s| {
                s.sampler.cuts = None
            })
            .absolute(642. * u, edit_y),
        )
        .child(
            p.label(
                format!(
                    "Pad {:02}  ·  {:.1} ms",
                    pad + 1,
                    (cuts[pad + 1] - cuts[pad]) as f64 * 1000. / f64::from(rate)
                ),
                12.,
                650.,
                p.dim,
            )
            .absolute(748. * u, edit_y + 6. * u),
        )
        .child(
            p.control(
                "sampler-reverse-pad",
                "Reverse pad",
                112.,
                a.reverse[pad],
                move |s| s.sampler.reverse[pad] = !s.sampler.reverse[pad],
            )
            .absolute(w - 132. * u, edit_y),
        );
    panel = panel
        .child(
            p.label(
                format!(
                    "PRE-GAIN     {:.3} s    /    {} Hz",
                    frames as f64 / f64::from(rate),
                    rate
                ),
                12.,
                650.,
                p.dim,
            )
            .absolute(w - 414. * u, 21. * u),
        )
        .child(
            p.control(
                "sampler-reverse",
                "Reverse all",
                132.,
                a.reverse.iter().all(|&r| r),
                |s| {
                    let reverse = !s.sampler.reverse.iter().all(|&r| r);
                    s.sampler.reverse.fill(reverse);
                },
            )
            .absolute(w - 152. * u, 14. * u),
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
                .absolute(x, y + 164. * u),
        );
    }
    // Bound waveform work even on a long clip. Every bin is inside the
    // exact half-open region used by the engine's slice voice.
    for i in 0..16 {
        let x = 20. * u + i as f32 * pitch;
        let active = i == a.pad;
        let start = range.start + cuts[i];
        let n = cuts[i + 1] - cuts[i];
        let mut wave = Shape::new();
        let color = if active { p.accent } else { p.dim };
        for j in 0..24 {
            let bin = if a.reverse[i] { 23 - j } else { j };
            let lo = start + n * bin / 24;
            let hi = (start + n * (bin + 1) / 24).max(lo + 1);
            let peak = (lo..hi)
                .step_by((hi - lo).div_ceil(64))
                .map(|k| {
                    audio.channel(0)[k]
                        .abs()
                        .max(audio.channel(audio.num_channels() - 1)[k].abs())
                })
                .fold(0., f32::max)
                .clamp(0.015, 1.);
            wave = wave.rounded_rect(
                [j as f32 * 3., 50. * (1. - peak), 2., 100. * peak],
                0.5,
                color,
            );
        }
        let width = pitch - 4. * u;
        let strip_w = pitch * 16.;
        // The interactive shell spans the full column pitch — gaps included —
        // so a press aimed at a slice edge never falls into a dead zone. The
        // waveform visual keeps its inset width inside.
        panel = panel
            .child(
                el().size(pitch, wave_h)
                    .key(format!("sampler-wave-{i}"))
                    .help(format!(
                        "Slice {:02}. Click selects the pad; drag a column edge to move its cut.",
                        i + 1
                    ))
                    .absolute(x, 48. * u)
                    .child(
                        el().size(width, wave_h)
                            .fill(if active {
                                p.bg.mix(p.accent, 0.14)
                            } else {
                                p.bg
                            })
                            .child(canvas(wave.view_box(72., 100.)).size(width, wave_h)),
                    )
                    .on_drag(move |s: &mut Studio, d, tx| {
                        tx.instant();
                        if d.cancelled() {
                            s.sampler.drag_edge = None;
                            return;
                        }
                        let x = i as f32 * pitch + d.x;
                        if d.phase == rune::Phase::Down {
                            s.sampler.drag_edge = nearest_edge(strip_w, x, 7. * u);
                            match s.sampler.drag_edge {
                                // Keep the grab offset so the cut tracks the
                                // pointer instead of jumping to it.
                                Some(edge) => d.data = x - edge as f32 * pitch,
                                None => s.sampler.pad = i,
                            }
                        }
                        let Some(edge) = s.sampler.drag_edge else {
                            return;
                        };
                        let mut cuts = s.sampler.boundaries(source);
                        let target =
                            ((x - d.data) / strip_w * frames as f32).round().max(0.) as usize;
                        cuts[edge] = clamp_cut(&cuts, frames, edge, target);
                        s.sampler.cuts = Some((source, cuts));
                        if d.phase == rune::Phase::Up {
                            s.sampler.drag_edge = None;
                        }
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
                .absolute(x, y),
            )
            .child(
                p.label(
                    format!("{:02}", i + 1),
                    12.,
                    650.,
                    if i % 4 == 0 { p.accent } else { p.dim },
                )
                .absolute(x + 4. * u, y + 167. * u),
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
                .absolute(x, y + 190. * u),
            );
        if let Some(hit) = a.steps[i] {
            panel = panel.child(
                el().size(width * f32::from(hit.velocity) / 127., 3. * u)
                    .fill(p.accent)
                    .absolute(x, y + 221. * u),
            );
        }
    }
    if let Some(edge) = a.drag_edge {
        panel = panel.child(
            el().size(2., wave_h)
                .fill(p.accent)
                .absolute(20. * u + edge as f32 * pitch - 1., 48. * u),
        );
    }
    let y = y + 40. * u;
    panel = panel.child(
        p.label(format!("PAD {:02}", pad + 1), 13., 750., p.accent)
            .absolute(20. * u, y + 52. * u),
    );
    let values = [
        format!("Pitch {:+} st", a.pitch[pad]),
        format!("Gain {:+} dB", a.gain[pad]),
        if a.decay[pad] == 0 {
            "Full tail".into()
        } else {
            format!("Decay {} ms", a.decay[pad])
        },
        format!("Swing {}%", a.swing),
        format!("Attack {} ms", a.attack[pad]),
    ];
    let ranges = [
        (i32::from(a.pitch[pad]), -12, 12, 1),
        (i32::from(a.gain[pad]), -60, 6, 1),
        (i32::from(a.decay[pad]), 0, 2000, 25),
        (i32::from(a.swing), 0, 60, 5),
        (i32::from(a.attack[pad]), 0, 200, 5),
    ];
    let cell = (w / u - 110.) / values.len() as f32;
    let rail = (cell - 80.).max(12.) * u;
    for (k, label) in values.iter().enumerate() {
        let (value, lo, hi, step) = ranges[k];
        let x = (110. + k as f32 * cell) * u;
        let ratio = (value - lo) as f32 / (hi - lo) as f32;
        let to_value = move |v: f64| lo + ((v - lo as f64) / step as f64).round() as i32 * step;
        let mut slider = el()
            .key(format!("sampler-slider-{k}"))
            .role("slider")
            .label(label.to_owned())
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .size(rail, 36. * u)
            .range_value(value as f64, lo as f64, hi as f64)
            .range_step(step as f64)
            .help("Drag to set the value. Use arrow keys for precise steps.")
            .child(
                p.label(label, 12., 650., p.ink)
                    .w(rail)
                    .truncate()
                    .absolute(0., 0.),
            )
            .child(el().size(rail, 4. * u).fill(p.grid).absolute(0., 24. * u))
            .child(
                el().size(rail * ratio, 4. * u)
                    .fill(p.accent)
                    .absolute(0., 24. * u),
            );
        if lo < 0 {
            slider = slider.child(
                el().size(u, 12. * u)
                    .fill(p.ink)
                    .absolute(rail * (-lo) as f32 / (hi - lo) as f32, 20. * u),
            );
        }
        panel = panel.child(
            slider
                .child(
                    el().size(8. * u, 12. * u)
                        .radius(3. * u)
                        .fill(p.ink)
                        .absolute((rail - 8. * u) * ratio, 20. * u),
                )
                .on_step(move |s: &mut Studio, d, _| {
                    s.sampler.set_control(pad, k, value + d as i32 * step)
                })
                .on_step_limit(move |s: &mut Studio, end, _| {
                    s.sampler.set_control(pad, k, if end { hi } else { lo })
                })
                .on_set_value(move |s: &mut Studio, v, _| {
                    s.sampler
                        .set_control(pad, k, to_value(v.clamp(lo as f64, hi as f64)))
                })
                .on_drag(move |s: &mut Studio, d, tx| {
                    if d.phase == rune::Phase::Down {
                        d.data = value as f32;
                    }
                    let v = lo as f64 + (hi - lo) as f64 * (d.x / rail).clamp(0., 1.) as f64;
                    s.sampler.set_control(
                        pad,
                        k,
                        if d.cancelled() {
                            d.data as i32
                        } else {
                            to_value(v)
                        },
                    );
                    tx.instant();
                })
                .absolute(x + 34. * u, y + 42. * u),
        );
        for (delta, sign, offset) in [(-1, "−", 0.), (1, "+", cell - 42.)] {
            panel = panel.child(
                p.control(
                    &format!("sampler-adjust-{k}-{delta}"),
                    sign,
                    30.,
                    false,
                    move |s| s.sampler.set_control(pad, k, value + delta * step),
                )
                .label(format!("{label} {sign}"))
                .absolute(x + offset * u, y + 46. * u),
            );
        }
    }
    let left = 244.;
    {
        panel = panel.child(
            p.label("Tap to place · repeat to clear", 13., 650., p.dim)
                .absolute(20. * u, y + 94. * u),
        );
    }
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
                .absolute(x * u, y + 95. * u),
        );
        for (i, n) in choices.into_iter().enumerate() {
            let selected = current == n;
            let caption = if j == 0 {
                n.to_string()
            } else {
                format!("×{n}")
            };
            panel = panel.child(p.control(&format!("sampler-choice-{j}-{n}"), &caption, 36., selected, move |s| {
                if j == 0 { s.sampler.velocity = n; } else { s.sampler.repeats = n; }
            }).label(format!("{title} {n}{}", if selected { ", selected" } else { "" }))
              .help("Sets the next hit. Tap a step to place it, or tap the same hit again to clear it.")
              .press_on_return().absolute((x + 58. + i as f32 * 39.) * u, y + 88. * u));
        }
    }
    panel
        .child(
            p.control("sampler-sequence", "In order", 88., false, |s| {
                s.sampler.steps = ordered()
            })
            .absolute(w - 298. * u, y + 88. * u),
        )
        .child(
            p.control("sampler-flip", "Flip order", 88., false, |s| {
                s.sampler.steps.reverse()
            })
            .absolute(w - 202. * u, y + 88. * u),
        )
        .child(
            p.control("sampler-clear", "Clear", 78., false, |s| {
                s.sampler.steps.fill(None)
            })
            .absolute(w - 106. * u, y + 88. * u),
        )
        .child(
            p.label(
                "Print appends a new audio clip at track end. Only printed audio is saved.",
                13.,
                600.,
                p.dim,
            )
            .absolute(20. * u, y + 211. * u),
        )
        .child(
            p.control("sampler-print-pad", "Print pad", 112., false, move |s| {
                print(s, source, true)
            })
            .absolute(w - 272. * u, y + 203. * u),
        )
        .child(
            p.control("sampler-print-bar", "Print bar", 130., true, move |s| {
                print(s, source, false)
            })
            .absolute(w - 150. * u, y + 203. * u),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let song = crate::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                view(s, &p, 1100., 620.)
            },
            (1100., 620.),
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
            rt.state.sampler.drag_edge, None,
            "a mid-column press grabs no edge"
        );
        Ok(())
    }

    #[test]
    fn dragging_a_column_edge_moves_the_cut_and_clamps_at_neighbors() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        assert!(select_audio_clip(&mut rt.state), "fixture has audio");
        rt.frame(0.0);
        let src = source(&rt.state)?;
        let even = src.even();
        let [x, y, w, h] = wave_rect(&rt, 4);
        let press = (x + w - 1., y + h / 2.);
        rt.pointer_down(press.0, press.1);
        rt.frame(0.016);
        assert_eq!(
            rt.state.sampler.drag_edge,
            Some(5),
            "pressing the boundary grabs edge 5"
        );
        assert_eq!(rt.state.sampler.pad, 0, "edge grabs never reselect the pad");
        // Dragging right moves the cut with the pointer.
        rt.pointer_move(press.0 + 40., press.1);
        rt.frame(0.016);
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
        assert_eq!(rt.state.sampler.drag_edge, None, "release frees the edge");
        assert!(
            rt.state.sampler.cuts.is_some(),
            "the trim persists as a draft"
        );
        Ok(())
    }
}
