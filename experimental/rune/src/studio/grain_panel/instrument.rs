//! Explicit, dry project-crop auditions. The shared monitor has a single
//! owner; a finished worker never implies a note-on or permission to install.
use super::{
    BODY, Origin, Studio, Tokens, button, editor, frames::Span, project, texture::Texture,
};
use crate::design::{CAPTION, NUMBER};
use crate::workspace_ui::cue_meter::{self, CueLevels, CueMeterModel};
use crate::{browser, typing, workspace};
use anyhow::{Context, Result, ensure};
use rizz_core::{ClipId, Document, TrackId};
use rizzdaw_rune::controller::manifold::grain_voice::print::recipe::{Donor, Performance, Recipe};
use rizzdaw_rune::controller::{
    manifold::{
        grain_voice::{GrainVoice, print},
        granular::GrainSource,
    },
    monitor::{GrainCue, Input},
};
use rune::{El, TextEdit, Tx, col, row, text, text_input};
use std::{
    path::Path,
    thread::JoinHandle,
    time::{Duration, Instant},
};

const GATE: Duration = Duration::from_millis(450);
const HOLD_LIMIT: Duration = Duration::from_secs(30);
const FRESH: Duration = Duration::from_millis(120);
const FORGET: Duration = Duration::from_millis(500);
const VELOCITY: f32 = 0.65;
const EXAMPLE: &str = "60:48 60:112 - 67";
pub(super) fn height(width: f32) -> f32 {
    if width >= 480. { 152. } else { 196. }
}

#[path = "donor.rs"]
mod donor;
#[cfg(test)]
#[path = "instrument_tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct State {
    phrase: TextEdit,
    donor: Option<donor::Choice>,
    job: Option<Job>,
    // Stopping the keys retires the live
    // monitor even when the capture revision survives (e.g. Escape).
    monitor_epoch: u64,
    ready: Option<Stamp>,
    cue: Option<GrainCue>,
    published: Option<[f32; 5]>,
    peaks: Option<([f32; 2], Instant)>,
    stale: bool,
    next_read: Option<Instant>,
    hold: bool,
    gate: Option<(u8, Instant)>,
    message: String,
}

impl State {
    fn reset_gate(&mut self) {
        self.hold = false;
        self.clear_gate();
    }

    fn clear_gate(&mut self) {
        self.gate = None;
        self.peaks = None;
        self.stale = false;
        self.next_read = None;
    }

    fn levels(&self, visible: bool) -> CueLevels {
        match self.peaks.filter(|_| visible) {
            None => CueLevels::Unavailable,
            Some((pair, _)) if self.stale => CueLevels::Stale(pair),
            Some(([0., 0.], _)) => CueLevels::MeasuredSilence,
            Some((pair, _)) => CueLevels::Live(pair),
        }
    }

    // A redraw can precede the next service poll (e.g. after a long hold).
    // Never extend the life of the last block just because its timer is late.
    fn cue_at(&self, now: Instant) -> Option<CueLevels> {
        let running = self.gate.is_some_and(|(_, end)| now < end);
        match self.peaks {
            Some((_, at)) if now >= at + FORGET => running.then_some(CueLevels::Unavailable),
            Some((pair, at)) if now >= at + FRESH => Some(CueLevels::Stale(pair)),
            _ if running || self.peaks.is_some() => Some(self.levels(true)),
            _ => None,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn discard_performance(&mut self) {
        self.phrase = TextEdit::default();
        self.donor = None;
    }

    pub(super) fn printing(&self) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.stamp.monitor_epoch.is_none())
    }

    fn printing_region(&self) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.stamp.region.is_some())
    }
}

struct Stamp {
    selection: project::Selection,
    revision: u64,
    rate: u32,
    region: Option<(TrackId, ClipId)>,
    // A separate offline print may outlive Stop keys.
    monitor_epoch: Option<u64>,
}

impl Stamp {
    fn current(&self, s: &Studio) -> bool {
        s.grain_panel.texture_edit.is_none() && self.installed_current(s)
    }

    fn installed_current(&self, s: &Studio) -> bool {
        self.selection.current(s)
            && self.rate == s.song.ctl.render_rate()
            && editor::current(s, self.revision)
            && self.region.is_none_or(|id| donor::target(s) == Some(id))
            && self
                .monitor_epoch
                .is_none_or(|epoch| epoch == s.grain_panel.instrument.monitor_epoch)
            && workspace::mounted(s, workspace::Panel::Grains)
    }
}

// A pane change retires audition without editing the musical inputs. Compare
// those inputs instead of the mount revision while the browser decodes.
pub(super) struct PrintOwner {
    stamp: Stamp,
    crop: Span,
    texture: Texture,
    position: f32,
    spray: f32,
    phrase: String,
}

impl PrintOwner {
    fn capture(s: &Studio, stamp: Stamp) -> Option<Self> {
        let capture = s.grain_panel.capture.as_ref()?;
        let Origin::Clip { crop, texture, .. } = &capture.origin else {
            return None;
        };
        Some(Self {
            stamp,
            crop: crop.current,
            texture: *texture,
            position: capture.preview.position,
            spray: capture.preview.spray,
            phrase: s.grain_panel.instrument.phrase.text.clone(),
        })
    }

    pub(super) fn current(&self, s: &Studio) -> bool {
        let panel = &s.grain_panel;
        let Some(capture) = &panel.capture else {
            return false;
        };
        let Origin::Clip { crop, texture, .. } = &capture.origin else {
            return false;
        };
        self.stamp.selection.current(s)
            && capture.current(s)
            && self.stamp.rate == s.song.ctl.render_rate()
            && !panel.editing()
            && !panel.loader.waiting()
            && panel.ui.drag.is_none()
            && self.crop == crop.current
            && self.texture == *texture
            && self.position == capture.preview.position
            && self.spray == capture.preview.spray
            && match self.stamp.region {
                Some(id) => donor::target(s) == Some(id),
                None => self.phrase == panel.instrument.phrase.text,
            }
    }
}

struct Job {
    stamp: Stamp,
    handle: JoinHandle<Result<Output>>,
    drain_deadline: Option<Instant>,
}

enum Output {
    Prepared(Box<GrainVoice>),
    Printed(print::Published, i64),
}

fn monitor_free(s: &Studio) -> bool {
    !s.lost
        && s.prompt.is_none()
        && !typing::ready(s)
        && !typing::warming(s)
        && !crate::forge::keybed::eligible(s)
        && !crate::midiin::monitoring(s)
}

impl Studio {
    /// A pristine source audition needs no discard decision. Once edited,
    /// its lifetime is independent of the document's saved revision.
    pub(crate) fn grain_preview_edited(&self) -> bool {
        let panel = &self.grain_panel;
        let Some(capture) = &panel.capture else {
            return false;
        };
        let Origin::Clip {
            selection,
            crop,
            texture,
            ..
        } = &capture.origin
        else {
            return false;
        };
        self.grain_preview_only()
            && (selection.recipe.is_some()
                || crop.current != crop.bounds
                || *texture != Texture::default()
                || capture.preview.position != capture.original.position
                || capture.preview.spray != capture.original.spray
                || !panel.instrument.phrase.text.is_empty()
                || panel.instrument.donor.is_some()
                || panel.texture_edit.is_some()
                || panel.entry.is_some()
                || panel.ui.drag.is_some())
    }

    /// A verified Arrangement clip is a source, not a saved performance.
    /// Keep this separate from document dirtiness: Save must never render
    /// audio, manufacture a recipe or add a history entry by itself.
    pub(crate) fn grain_preview_only(&self) -> bool {
        let panel = &self.grain_panel;
        let Some(capture) = &panel.capture else {
            return false;
        };
        let Origin::Clip {
            selection,
            crop,
            texture,
            ..
        } = &capture.origin
        else {
            return false;
        };
        if selection.session != self.session_id {
            return false;
        }
        let Some(saved) = selection.recipe.as_deref() else {
            return true;
        };
        if panel.editing()
            || panel.ui.drag.is_some()
            || saved.source.region() != (crop.current.start..crop.current.end)
            || saved.position != capture.preview.position
            || saved.spray != capture.preview.spray
            || saved.size_ms != texture.size_ms
            || saved.density != texture.density
            || saved.pitch != texture.pitch
        {
            return true;
        }
        match &saved.performance {
            Performance::Phrase(text) => {
                *text != panel.instrument.phrase.text || panel.instrument.donor.is_some()
            }
            Performance::Region(_) => {
                !panel.instrument.phrase.text.is_empty() || donor::snapshot(self).is_none()
            }
        }
    }

    // Controller::stop already silences held and queued monitor events, even
    // when the transport queue rejects Stop. Keep the prepared voice and Hold
    // preference; a fresh press must attack rather than release the old gate.
    pub(crate) fn clear_grain_gate(&mut self) {
        self.grain_panel.instrument.clear_gate();
    }

    /// A transport pointer press should not leave the prepared instrument.
    /// Actual navigation, modals and window blur still retire its monitor.
    pub(crate) fn preserve_grain_focus(&self) -> bool {
        ready(self) && !self.grain_panel.editing() && self.grain_panel.ui.drag.is_none()
    }

    // The modal can appear without a focus transition. Retire an audition
    // once, even if the subtree subsequently loses focus. Keep the worker
    // slot until join; independent print jobs have no monitor epoch.
    pub(crate) fn retire_grain_audition(&mut self) -> bool {
        let state = &self.grain_panel.instrument;
        if state.ready.is_none()
            && !state
                .job
                .as_ref()
                .is_some_and(|job| job.stamp.monitor_epoch == Some(state.monitor_epoch))
        {
            return false;
        }
        interrupt(self);
        true
    }
}

pub(super) fn interrupt(s: &mut Studio) {
    let state = &mut s.grain_panel.instrument;
    state.monitor_epoch = state.monitor_epoch.wrapping_add(1);
    state.reset_gate();
    state.cue = None;
    state.published = None;
    state.message.clear();
    // An install from the typing worker may have superseded us since the
    // previous poll. In that case neither panic nor enqueue a late release.
    if state
        .ready
        .take()
        .is_some_and(|v| v.selection.session == s.session_id)
        && !typing::ready(s)
    {
        s.song.ctl.panic_monitor();
    }
    // Keep the handle: the old worker still owns the single decode slot.
}

fn prepare(
    doc: &Document,
    source: &GrainSource,
    project: &Path,
    rate: u32,
    position: f32,
    spray: f32,
    texture: Texture,
) -> Result<GrainVoice> {
    let stereo = source.read_stereo(doc, project, project::BUDGET)?;
    let mut voice = GrainVoice::prepare(stereo, source.rate(), rate)?;
    ensure!(
        voice.set_parameter(0, texture.size_ms)
            && voice.set_parameter(1, texture.density)
            && voice.set_parameter(2, position)
            && voice.set_parameter(3, texture.pitch)
            && voice.set_parameter(4, spray),
        "Invalid grain controls"
    );
    Ok(voice)
}

// Each token lasts one beat. Quantize absolute edges so fractional frames per
// beat never accumulate timing error; the writer adds the release tail.
fn notes(phrase: &str, rate: u32, bpm: f64) -> Result<Vec<print::Note>> {
    ensure!(
        (8_000..=192_000).contains(&rate),
        "Invalid grain print rate"
    );
    ensure!(bpm.is_finite() && bpm > 0., "Invalid tempo");
    let edge = |i: usize| (i as f64 * 60. * f64::from(rate) / bpm).round() as u64;
    let mut notes = Vec::new();
    for (i, word) in phrase.split_whitespace().enumerate() {
        ensure!(
            i < 64 && edge(i + 1) <= 30 * u64::from(rate),
            "Use at most 64 beats and 30 seconds"
        );
        if word == "-" {
            continue;
        }
        // Bare pitches retain the original audition velocity. MIDI velocity
        // zero means note-off, so only a dash can stand for a rest.
        let (pitch, velocity) = if let Some((pitch, amount)) = word.split_once(':') {
            let value = amount
                .parse::<u8>()
                .ok()
                .filter(|v| (1..=127).contains(v))
                .context("Use velocity 1–127 after the colon, e.g. 60:96")?;
            (pitch, f32::from(value) / 127.)
        } else {
            (word, VELOCITY)
        };
        let pitch = pitch
            .parse::<u8>()
            .ok()
            .filter(|p| (36..=84).contains(p))
            .context("Use MIDI 36–84 or - for a rest")?;
        notes.push(print::Note {
            start: edge(i),
            end: edge(i + 1),
            pitch,
            velocity,
        });
    }
    ensure!(!notes.is_empty(), "Enter at least one note");
    Ok(notes)
}

// A successful print adds and selects a track. Instrument drafts and jobs
// can appear without changing the document revision in the worker stamp.
pub(super) fn edit_conflict(s: &Studio) -> Option<&'static str> {
    if s.song.ctl.forge_edit_active() {
        Some("Wait for the Forge print")
    } else if crate::forge::pending(s) {
        Some("Finish or cancel the Forge edit")
    } else if crate::native_part::print_pending(s) {
        Some("Wait for the Strings print")
    } else if crate::native_part::discovery::busy(s) {
        Some("Finish or cancel the Strings edit")
    } else if s.edit.rename_entry.is_some() || s.edit.fade_entry.is_some() {
        Some("Finish or cancel the clip inspector edit")
    } else if s.prompt.is_some() || s.project_path.active() || s.song.ctl.undo_stack().in_gesture()
    {
        Some("Finish the current edit or dialog")
    } else if s.performance_take.active() {
        Some("Keep or discard the MIDI take")
    } else if s.automation.active() || s.record.active() || s.midiin.active() {
        Some("Finish the current take")
    } else {
        None
    }
}

fn import_conflict(s: &Studio) -> Option<&'static str> {
    edit_conflict(s).or_else(|| {
        s.song
            .ctl
            .browser_import_active()
            .then_some("Wait for audio import")
    })
}

fn start(s: &mut Studio, revision: u64, printing: bool) -> Result<()> {
    start_for(s, revision, printing.then_some(PrintSource::Phrase))
}

pub(super) fn valid_performance(recipe: &Recipe) -> bool {
    match &recipe.performance {
        Performance::Phrase(text) => notes(text, recipe.rate, f64::from_bits(recipe.tempo_bits))
            .is_ok_and(|events| events == recipe.events),
        Performance::Region(_) => true,
    }
}

// Publish only after the loader verified the entire historical edit window.
pub(super) fn apply_recall(s: &mut Studio) {
    let Some(c) = &mut s.grain_panel.capture else {
        return;
    };
    let Origin::Clip {
        selection,
        crop,
        texture,
        name,
    } = &mut c.origin
    else {
        return;
    };
    let Some(r) = &selection.recipe else { return };
    let region = r.source.region();
    crop.current = Span {
        start: region.start,
        end: region.end,
    };
    (c.preview.crop_start, c.preview.crop_end) = crop.current.normalized(crop.bounds);
    c.preview.position = r.position;
    c.preview.spray = r.spray;
    *texture = Texture {
        size_ms: r.size_ms,
        density: r.density,
        pitch: r.pitch,
    };
    *name = format!("Source for {name}");
    let state = &mut s.grain_panel.instrument;
    state.donor = None;
    match &r.performance {
        Performance::Phrase(text) => state.phrase = TextEdit::new(text.as_str()),
        Performance::Region(_) => {
            state.phrase = TextEdit::default();
            donor::restore(s);
        }
    }
}

enum PrintSource {
    Phrase,
    Region(TrackId, ClipId),
}

// Sound edits must not silently retime a recalled phrase. A newly authored
// phrase follows the current project; the original spelling retains its clock.
fn phrase_tempo(s: &Studio) -> Result<f64> {
    let panel = &s.grain_panel;
    if let Some(Origin::Clip { selection, .. }) = panel.capture.as_ref().map(|c| &c.origin)
        && let Some(recipe) = selection.recipe.as_deref()
        && let Performance::Phrase(saved) = &recipe.performance
        && saved == &panel.instrument.phrase.text
    {
        ensure!(
            recipe.rate == s.song.ctl.render_rate(),
            "Return to the saved sample rate to reproduce the phrase"
        );
        return Ok(f64::from_bits(recipe.tempo_bits));
    }
    Ok(s.song.doc().tempo().get())
}

// All offline sources share the same conflict checks, crop verification,
// publication and handoff. None prepares keys and never prints.
fn start_for(s: &mut Studio, revision: u64, request: Option<PrintSource>) -> Result<()> {
    let printing = request.is_some();
    let state = &s.grain_panel;
    if state.instrument.busy()
        || (!printing && state.instrument.ready.is_some())
        || state.loader.waiting()
        || state.editing()
        || state.ui.drag.is_some()
    {
        return Ok(());
    }
    let Some(capture) = state.capture.as_ref() else {
        return Ok(());
    };
    let Origin::Clip {
        selection,
        crop,
        texture,
        ..
    } = &capture.origin
    else {
        return Ok(());
    };
    let rate = s.song.ctl.render_rate();
    let stamp = Stamp {
        selection: selection.clone(),
        revision,
        rate,
        region: match &request {
            Some(PrintSource::Region(owner, clip)) => Some((*owner, *clip)),
            _ => None,
        },
        monitor_epoch: (!printing).then_some(state.instrument.monitor_epoch),
    };
    if !stamp.current(s) {
        return Ok(());
    }
    if printing && let Some(reason) = import_conflict(s) {
        anyhow::bail!("{reason} before printing");
    }
    ensure!(
        printing || monitor_free(s),
        "Monitor busy · close the live keyboard"
    );
    let doc = s.song.doc().clone();
    let recalled = selection.recipe.as_deref();
    let media_id = recalled.map_or(selection.media, |r| r.source.media_id());
    let media = doc.media().get(&media_id).context("Missing clip source")?;
    let Span { start, end } = crop.current;
    ensure!(
        start >= crop.bounds.start && end <= crop.bounds.end,
        "Crop outside verified clip"
    );
    let source = GrainSource::new(media, start..end)?;
    let path = selection.path.clone();
    let position = capture.preview.position;
    let spray = capture.preview.spray;
    let texture = *texture;
    let recipe = if let Some(request) = request {
        let mut tempo_bits = doc.tempo().get().to_bits();
        let (performance, events) = match request {
            PrintSource::Phrase => {
                let text = &state.instrument.phrase.text;
                let tempo = phrase_tempo(s)?;
                tempo_bits = tempo.to_bits();
                (Performance::Phrase(text.clone()), notes(text, rate, tempo)?)
            }
            PrintSource::Region(owner, clip) => {
                if let Some(snapshot) = donor::snapshot(s) {
                    ensure!(
                        snapshot.rate == rate,
                        "Return to the saved sample rate or pick MIDI again"
                    );
                    tempo_bits = snapshot.tempo_bits;
                    (snapshot.performance.clone(), snapshot.events.clone())
                } else {
                    let events = print::region_notes(&s.song.ctl, owner, clip)?;
                    (
                        Performance::Region(Donor::snapshot(owner, clip, &events)?),
                        events,
                    )
                }
            }
        };
        Some(Recipe {
            source_clip: recalled.map_or(selection.clip, |r| r.source_clip),
            source: source.clone(),
            bounds: crop.bounds.start..crop.bounds.end,
            position,
            spray,
            size_ms: texture.size_ms,
            density: texture.density,
            pitch: texture.pitch,
            rate,
            tempo_bits,
            tick: s.position,
            performance,
            events,
        })
    } else {
        None
    };
    let handle = std::thread::Builder::new()
        .name("grain-instrument".into())
        .spawn(move || {
            let voice = prepare(&doc, &source, &path, rate, position, spray, texture)?;
            if let Some(recipe) = recipe {
                // write publishes a unique, no-replace name via an exclusive link.
                let tick = recipe.tick;
                Ok(Output::Printed(recipe.write(voice, &doc, &path)?, tick))
            } else {
                Ok(Output::Prepared(Box::new(voice)))
            }
        })?;
    let state = &mut s.grain_panel.instrument;
    state.job = Some(Job {
        stamp,
        handle,
        drain_deadline: None,
    });
    state.message = if printing {
        "Printing phrase…"
    } else {
        "Preparing keys…"
    }
    .into();
    Ok(())
}

fn finish(s: &mut Studio, job: Job) -> Result<()> {
    let Job {
        stamp,
        handle,
        drain_deadline,
    } = job;
    let output = handle
        .join()
        .map_err(|_| anyhow::anyhow!("Grain worker stopped"))?;
    if !stamp.current(s) {
        if stamp.monitor_epoch.is_none() && stamp.selection.session == s.session_id {
            output?;
            s.notice = "Grain WAV saved in Rune Media · target changed, import skipped".into();
        }
        return Ok(());
    }
    match output? {
        Output::Prepared(voice) => {
            ensure!(monitor_free(s), "Monitor busy · prepare again");
            ensure!(
                drain_deadline.is_none(),
                "Finish the current keyboard block first"
            );
            typing::cancel(s);
            let cue = s
                .song
                .ctl
                .install_metered_grain_preview(voice, stamp.rate)?;
            let state = &mut s.grain_panel.instrument;
            state.reset_gate();
            state.cue = Some(cue);
            state.ready = Some(stamp);
        }
        Output::Printed(file, tick) => {
            if let Some(reason) = import_conflict(s) {
                s.notice = format!("Grain WAV saved in Rune Media · import skipped · {reason}");
                s.grain_panel.instrument.message = "WAV saved · import skipped".into();
                return Ok(());
            }
            let owner = PrintOwner::capture(s, stamp)
                .context("Grain WAV saved in Rune Media · source unavailable")?;
            browser::import_grain_print(s, &file, tick)
                .context("Grain WAV saved in Rune Media · import skipped")?;
            s.grain_panel.importing_print = Some(owner);
            s.grain_panel.instrument.message = "WAV saved in Rune Media · see import status".into();
        }
    }
    Ok(())
}

fn note_off(pitch: u8) -> Input {
    Input::NoteOff {
        sample: 0,
        channel: 0,
        pitch,
        note_id: i32::from(pitch),
    }
}

fn toggle_hold(s: &mut Studio) -> Result<()> {
    let state = &mut s.grain_panel.instrument;
    state.hold = !state.hold;
    if !state.hold {
        return release(s);
    }
    // Extend a sounding tap without another attack. Never revive an expired tap.
    let now = Instant::now();
    if let Some((_, end)) = &mut state.gate
        && now < *end
    {
        *end = now + HOLD_LIMIT;
    }
    Ok(())
}

fn release(s: &mut Studio) -> Result<()> {
    s.grain_panel.instrument.next_read = None;
    if let Some((pitch, _)) = s.grain_panel.instrument.gate.take() {
        s.song.ctl.monitor_input(note_off(pitch))?;
    }
    Ok(())
}

pub(super) fn ready(s: &Studio) -> bool {
    s.grain_panel
        .instrument
        .ready
        .as_ref()
        .is_some_and(|v| v.installed_current(s))
        && monitor_free(s)
}

// Only advance the installed voice. Pending prepares and offline prints
// keep their original revision and cannot land after an edit.
pub(super) fn controls_changed(s: &mut Studio) {
    let armed = ready(s);
    let panel = &mut s.grain_panel;
    panel.revision = panel.revision.wrapping_add(1);
    if let Some(c) = &mut panel.capture {
        c.preview.data_revision = panel.revision;
    }
    if armed && let Some(stamp) = &mut panel.instrument.ready {
        stamp.revision = panel.revision;
        publish_controls(s);
    } else {
        interrupt(s);
    }
}

fn live_controls(s: &Studio) -> Option<[f32; 5]> {
    let panel = &s.grain_panel;
    let c = panel.capture.as_ref()?;
    let Origin::Clip { texture, .. } = &c.origin else {
        return None;
    };
    let t = super::texture::shown(s, *texture);
    let mut values = [
        t.size_ms,
        t.density,
        c.preview.position,
        t.pitch,
        c.preview.spray,
    ];
    if let Some(d) = &panel.ui.drag
        && d.cloud == c.preview.key
        && d.revision == panel.revision
    {
        match d.target {
            super::CloudTarget::Position => values[2] = d.current,
            super::CloudTarget::Spray => values[4] = d.current,
            _ => {}
        }
    }
    Some(values)
}

fn publish_controls(s: &mut Studio) {
    if let Some(cue) = &s.grain_panel.instrument.cue
        && let Some(values) = live_controls(s)
        && s.grain_panel.instrument.published != Some(values)
    {
        cue.set_controls(values);
        s.grain_panel.instrument.published = Some(values);
    }
}

pub(super) fn prepare_enabled(s: &Studio) -> bool {
    let panel = &s.grain_panel;
    // An armed button is Stop, including during an independent print.
    ready(s)
        || (!panel.instrument.busy()
            && !panel.editing()
            && panel.ui.drag.is_none()
            && monitor_free(s))
}

fn play(s: &mut Studio, revision: u64, pitch: u8) -> Result<()> {
    if !ready(s)
        || !editor::current(s, revision)
        || s.grain_panel.editing()
        || s.grain_panel.ui.drag.is_some()
    {
        return Ok(());
    }
    let attack = Input::NoteOn {
        sample: 0,
        channel: 0,
        pitch,
        note_id: i32::from(pitch),
        velocity: VELOCITY,
    };
    let state = &mut s.grain_panel.instrument;
    let now = Instant::now();
    if state.hold && state.gate.is_some_and(|(p, end)| p == pitch && now < end) {
        return release(s);
    }
    // The cue measures the installed cloud, not an individual key. Overlapping
    // taps must not discard unread blocks, blank the display or refresh the
    // timestamp of an old measurement. Drain a previous tail only on restart.
    if state.gate.is_none_or(|(_, end)| now >= end) {
        if let Some(cue) = &state.cue {
            let _ = cue.take();
        }
        state.peaks = None;
        state.stale = false;
        state.next_read = Some(now);
    }
    if let Some((previous, _)) = state.gate {
        s.song.ctl.monitor_inputs(&[note_off(previous), attack])?;
    } else {
        s.song.ctl.monitor_input(attack)?;
    }
    state.gate = Some((pitch, now + if state.hold { HOLD_LIMIT } else { GATE }));
    Ok(())
}

fn report(s: &mut Studio, err: anyhow::Error) {
    s.notice = format!("Grain · {err:#}");
    s.grain_panel.instrument.message = err.to_string();
}

pub(super) fn wake(s: &Studio, tx: &mut Tx) {
    let state = &s.grain_panel.instrument;
    if let Some((_, end)) = state.gate {
        tx.wake_after(
            end.saturating_duration_since(Instant::now())
                .min(Duration::from_millis(12)),
        );
    } else if state.busy() {
        tx.wake_after(Duration::from_millis(12));
    }
}

pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.grain_panel.instrument.ready.is_some() && !ready(s) {
        interrupt(s);
        changed = true;
    } else {
        // Follow uncommitted drags and restore authored values on Escape.
        publish_controls(s);
    }
    let now = Instant::now();
    // Release before reading: the mailbox has no capture timestamp. A late
    // poll must not present an unread block from an expired gate as fresh.
    if s.grain_panel
        .instrument
        .gate
        .is_some_and(|(_, end)| now >= end)
    {
        if let Err(err) = release(s) {
            interrupt(s);
            report(s, err);
        }
        changed = true;
    }
    let state = &mut s.grain_panel.instrument;
    if let (Some(next), Some(cue), Some(_)) = (state.next_read, &state.cue, state.gate)
        && now >= next
    {
        if let Some(pair) = cue.take() {
            state.peaks = Some((pair, now));
            state.stale = false;
            changed = true;
        }
        state.next_read = Some(now + Duration::from_millis(33));
    }
    if let Some((_, sampled)) = state.peaks {
        if now >= sampled + FORGET {
            state.peaks = None;
            changed = true;
        } else {
            if !state.stale && now >= sampled + FRESH {
                state.stale = true;
                changed = true;
            }
            let expires = sampled + if state.stale { FORGET } else { FRESH };
            tx.wake_after(expires - now);
        }
    }
    poll_job(s, tx) || changed
}

pub(super) fn poll_job(s: &mut Studio, tx: &mut Tx) -> bool {
    poll_completion(s, tx, Instant::now(), |s| {
        s.song.ctl.monitor_block_drained()
    })
}

fn poll_completion(
    s: &mut Studio,
    tx: &mut Tx,
    now: Instant,
    drained: impl FnOnce(&mut Studio) -> bool,
) -> bool {
    let mut changed = false;
    if s.grain_panel
        .instrument
        .job
        .as_ref()
        .is_some_and(|job| job.handle.is_finished())
        && let Some(mut job) = s.grain_panel.instrument.job.take()
    {
        // Losing focus cancels the old epoch immediately, but its queued
        // events are consumed only at the next audio block. Keep the fresh
        // worker in its original slot; never rebase it after a focus change.
        if job.stamp.monitor_epoch.is_some()
            && job.stamp.current(s)
            && monitor_free(s)
            && !drained(s)
        {
            let deadline = job
                .drain_deadline
                .get_or_insert(now + Duration::from_millis(250));
            if now < *deadline {
                s.grain_panel.instrument.job = Some(job);
                wake(s, tx);
                return false;
            }
        } else {
            job.drain_deadline = None;
        }
        s.grain_panel.instrument.message.clear();
        if let Err(err) = finish(s, job) {
            report(s, err);
        }
        changed = true;
    }
    wake(s, tx);
    changed
}

// Printing renders its own voice. A busy monitor or unprepared keys must
// never prevent an otherwise valid phrase from becoming project audio.
fn print_block(s: &Studio, editing: bool) -> Option<String> {
    let state = &s.grain_panel.instrument;
    if state.printing() {
        Some("Printing WAV… Keep this source open for import".into())
    } else if state.busy() {
        Some("Wait for key preparation".into())
    } else if let Some(reason) = import_conflict(s) {
        Some(reason.into())
    } else if editing {
        Some("Finish editing to print".into())
    } else if state.phrase.text.trim().is_empty() {
        Some("Type a phrase or choose Example to print".into())
    } else {
        phrase_tempo(s)
            .and_then(|tempo| notes(&state.phrase.text, s.song.ctl.render_rate(), tempo))
            .err()
            .map(|err| err.to_string())
    }
}

// Display only after print_block has validated the phrase. Keep the actual
// editable string, including velocities and rests, intact for recipe recall.
fn phrase_caption(phrase: &str) -> String {
    let beats = phrase.split_whitespace().count();
    let mut caption = format!("{beats} {} ·", if beats == 1 { "beat" } else { "beats" });
    for word in phrase.split_whitespace().take(6) {
        caption.push(' ');
        if word == "-" {
            caption.push_str("rest");
        } else if let Ok(pitch) = word.split(':').next().unwrap_or_default().parse() {
            caption.push_str(&crate::browser_forge::note_name(pitch));
        }
    }
    if beats > 6 {
        caption.push_str(" …");
    }
    caption
}

pub(super) fn view(s: &Studio, t: Tokens, width: f32, revision: u64, texture: Texture) -> El {
    let state = &s.grain_panel.instrument;
    let now = Instant::now();
    let armed = ready(s);
    let epoch = state.monitor_epoch;
    let editing = s.grain_panel.editing() || s.grain_panel.ui.drag.is_some();
    let monitor_blocked = !monitor_free(s);
    let wide = width >= 480.;
    let entry_hint = super::texture::entry_hint(s);
    let status = if let Some(hint) = entry_hint.as_deref() {
        hint
    } else if !state.message.is_empty() {
        state.message.as_str()
    } else if state.busy() {
        "Finishing old job…"
    } else if monitor_blocked {
        if s.lost {
            "Check audio output"
        } else {
            "Close live keyboard or MIDI monitor"
        }
    } else if armed && state.hold {
        "Hold · tap again to stop · 30 s max"
    } else if editing && !armed {
        "Finish editing to prepare"
    } else if armed {
        "Tap C4–C5 · 450 ms"
    } else {
        "Prepare to play C4–C5"
    };
    let prepare = button(
        t,
        "grain-prepare",
        if armed { "Stop" } else { "Prepare keys" },
        "Prepare this crop for dry audition or stop its keys",
        if armed { 44. } else { 112. },
        move |s| {
            if !editor::current(s, revision) || s.grain_panel.instrument.monitor_epoch != epoch {
                return;
            }
            if armed {
                interrupt(s);
            } else if let Err(err) = start(s, revision, false) {
                report(s, err);
            }
        },
    )
    .help("Prepare the verified crop, then tap a key. Enable Hold to edit size, density, pitch, position and spray while playing. Prepare again after changing the crop.")
    .fill(if !armed && prepare_enabled(s) { t.accent.alpha(0.28) } else { t.raised })
    .press_on_return()
    .disabled(!prepare_enabled(s));
    // Rune resolves a held press by path at release. A replacement crop
    // must not inherit a Print press, or turn a held Stop into Prepare.
    let mut piano = row().key(format!("grain-pads-{epoch}")).gap(4.);
    for (pitch, name) in [
        (60, "C4"),
        (62, "D4"),
        (64, "E4"),
        (65, "F4"),
        (67, "G4"),
        (69, "A4"),
        (71, "B4"),
        (72, "C5"),
    ] {
        let mut key = button(
            t,
            &format!("grain-note-{pitch}"),
            name,
            &if state.hold {
                format!("Play {name}, MIDI {pitch} for up to 30 seconds, tap again to release")
            } else {
                format!("Play {name}, MIDI {pitch}, auto-release after 450 milliseconds")
            },
            (width - 28.) / 8.,
            move |s| {
                if s.grain_panel.instrument.monitor_epoch != epoch {
                    return;
                }
                if let Err(err) = play(s, revision, pitch) {
                    interrupt(s);
                    report(s, err);
                }
            },
        )
        .h(if wide { 36. } else { 28. })
        .border(1., if armed && !editing { t.accent.alpha(0.6) } else { t.stroke })
        .fill(if armed && !editing { t.accent.alpha(0.12) } else { t.background })
        .help(format!(
            "Fresh gate: first grain after about {:.1} ms ({} grains/s). Tap: 450 ms. Hold: up to 30 s; tap the same pad again to release. MIDI note − 60 + trim is limited to ±24 st.",
            texture.onset_ms(), texture.density,
        ))
        // One activation path for pointer, keyboard and accessibility. The
        // gate owns release; pointer-up must not trigger another tap.
        .press_on_down()
        .press_on_return()
        .disabled(!armed || editing);
        if state.gate.is_some_and(|(p, end)| p == pitch && now < end) {
            key = key.fill(t.accent.alpha(0.4));
        }
        piano = piano.child(key);
    }
    let empty = state.phrase.text.trim().is_empty();
    let blocked = print_block(s, editing);
    let phrase = text_input(&state.phrase, NUMBER)
        .key("grain-phrase")
        .label("Grain print phrase: MIDI pitch 36–84, optional colon and velocity 1–127, dash for rest, one quarter note each")
        .help("Separate beats with spaces. Try 60:48 60:112 - 67 for a soft note, an accent, a rest and a note at pad velocity. The last note releases over 80 ms.")
        .single_line()
        .max_len(447) // 64 pitch:velocity tokens plus spaces
        .placeholder(if s.grain_panel.advanced { EXAMPLE } else if wide { "Enter MIDI notes" } else { "Notes" }, t.secondary)
        .size(width - 106. - if empty { 78. } else { 0. } - if wide { 52. } else { 0. }, 28.)
        .padding(4.)
        .fill(t.background)
        .color(t.text)
        .border(1., t.stroke)
        .on_edit_opt(move |s: &mut Studio| {
            editor::current(s, revision).then_some(&mut s.grain_panel.instrument.phrase)
        });
    let print_label = if state.printing() && !state.printing_region() {
        "Printing…"
    } else if s.song.ctl.grain_import_active() {
        "Importing…"
    } else {
        "Print WAV"
    };
    let print_help = blocked.as_deref().unwrap_or(
        "Print the typed phrase, not key taps. Up to 64 beats and 30 s. Adds dry audio at the playhead on a new track. Save the project to keep that track. The WAV stays in Rune Media if import is cancelled.",
    );
    let print = button(
        t,
        "grain-print",
        print_label,
        "Save WAV and import at the playhead on a new track",
        102.,
        move |s| {
            if let Err(err) = start(s, revision, true) {
                report(s, err);
            }
        },
    )
    .press_on_return()
    .disabled(blocked.is_some())
    .fill(if blocked.is_some() {
        t.raised
    } else {
        t.accent.alpha(0.32)
    })
    .help(print_help.to_owned());
    let onset = text(format!("First grain ≈ {:.1} ms", texture.onset_ms()))
        .font(CAPTION).color(t.secondary).key("grain-onset")
        .help("First spawn after a fresh gate, not measured latency. Short notes or a silent crop may produce no sound.");
    // Reuse the status slot: arming a key must never move the piano under
    // the pointer. Printing uses a separate voice; its button shows progress
    // while the installed monitor continues to play and report its own cue.
    let levels = state.cue_at(now);
    let meter = armed && !editing && entry_hint.is_none() && levels.is_some();
    let second_row = width < 338.;
    let status_w = width
        - if wide && (!meter || width >= 494.) {
            276.
        } else {
            120.
        };
    // The label identifies the gate, never the source of a particular peak:
    // a retrigger may still show the previous block from the shared cloud.
    let cue_face = |w| {
        let label = match state.gate {
            Some((pitch, end)) if now < end => format!("Gate {pitch}"),
            _ => "Released".into(),
        };
        cue_meter::compact(
            t,
            &CueMeterModel {
                key: "grain".into(),
                label,
                levels: levels.clone().unwrap_or(CueLevels::Unavailable),
                revision,
            },
            w,
        )
    };
    let face = if meter && !second_row {
        cue_face(status_w)
    } else {
        text(status.to_owned())
            .key("grain-play-status")
            .font(BODY)
            .color(t.accent)
            .w(status_w)
            .truncate()
            .help(status.to_owned())
    };
    let mut head = row()
        .key(format!("grain-arm-{epoch}-{armed}"))
        .gap(8.)
        .center_y()
        .child(prepare);
    // Split the existing 112 px prepare slot, keeping meter and pads fixed.
    if armed {
        let hold = state.hold;
        let sounding = hold && state.gate.is_some_and(|(_, end)| now < end);
        head = head.child(button(
            t, "grain-hold",
            if sounding { "Release" } else if hold { "Hold on" } else { "Hold" },
            if hold { "Turn off Hold and release the note" } else { "Hold notes for up to 30 seconds while editing" },
            60., move |s| {
                if s.grain_panel.instrument.monitor_epoch == epoch && ready(s)
                    && s.grain_panel.instrument.hold == hold
                    && let Err(err) = toggle_hold(s) {
                    interrupt(s);
                    report(s, err);
                }
            },
        ).press_on_return().fill(if hold { t.accent.alpha(0.4) } else { t.raised })
        .help("Hold a pad for up to 30 seconds while editing. Tap the same pad to stop, or turn Hold off to release and return to 450 ms taps."));
    }
    let head = head.child(face);
    let mut body = col()
        .key("grain-instrument")
        .size(width, height(width))
        .gap(4.);
    body = if wide && meter && width < 494. {
        body.child(head)
    } else if wide {
        body.child(head.child(onset))
    } else {
        body.child(head).child(if second_row {
            if meter {
                cue_face(width)
            } else {
                onset.h(cue_meter::COMPACT_H)
            }
        } else {
            onset
        })
    };
    let mut output = row()
        .key(format!("grain-output-{revision}"))
        .gap(4.)
        .center_y();
    if wide {
        output = output.child(text("Phrase").font(BODY).color(t.text).w(48.));
    }
    output = output.child(phrase);
    if empty {
        output = output.child(
            button(
                t,
                "grain-use-phrase",
                "Example",
                "Fill in a four-beat example phrase",
                74.,
                move |s| {
                    if editor::current(s, revision)
                        && !s.grain_panel.editing()
                        && s.grain_panel.instrument.phrase.text.trim().is_empty()
                    {
                        s.grain_panel.instrument.phrase = TextEdit::new(EXAMPLE);
                    }
                },
            )
            .press_on_return()
            .disabled(editing || state.busy())
            .help(format!("Fill in {EXAMPLE}. Press Print WAV to render it.")),
        );
    }
    let caption;
    let guidance = if let Some(reason) = blocked.as_deref() {
        reason
    } else if s.grain_panel.advanced {
        "MIDI 36–84 · 60:96 velocity · - rest · 1 beat each"
    } else {
        caption = phrase_caption(&state.phrase.text);
        &caption
    };
    let hint = |v: &str| {
        text(v.to_owned())
            .font(CAPTION)
            .color(t.secondary)
            .w(width)
            .truncate()
            .help(v.to_owned())
    };
    let body = body.child(piano).child(output.child(print));
    let body = if wide {
        body.child(hint(&format!("{guidance} → new track at playhead")).key("grain-print-status"))
    } else {
        body.child(hint(guidance).key("grain-print-status"))
            .child(hint("Print WAV → new track at playhead"))
    };
    body.child(donor::view(s, t, width, revision))
}
