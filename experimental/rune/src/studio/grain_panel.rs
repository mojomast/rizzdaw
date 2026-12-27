//! The F19 example is a static snapshot. Only verified project audio can
//! feed the optional dry monitor and phrase printer.
use crate::Studio;
use crate::design::{CAPTION, LABEL, NUMBER, SECTION, Tokens};
use crate::workspace_ui::cloud::{
    self, CloudAction, CloudHost, CloudIntent, CloudModel, CloudSize, CloudTarget, CloudUi,
    GrainVoice,
};
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};
use serde::Deserialize;

const FIXTURE: &str = include_str!("../../fixtures/uiw07-granular-cloud.json");
#[path = "grain_panel/editor.rs"]
mod editor;
#[path = "grain_panel/frames.rs"]
mod frames;
#[path = "grain_hints.rs"]
mod hints;
#[cfg(feature = "manifold-experimental")]
#[path = "grain_panel/instrument.rs"]
mod instrument;
#[cfg(feature = "manifold-experimental")]
#[path = "grain_panel/presets.rs"]
mod presets;
#[path = "grain_panel/project.rs"]
mod project;
#[path = "grain_panel/sources.rs"]
mod sources;
#[cfg(feature = "manifold-experimental")]
#[path = "grain_panel/texture.rs"]
mod texture;
pub(crate) use project::request as request_clip;
const KEY: &str = "f19";

#[derive(Default)]
pub(crate) struct State {
    ui: CloudUi,
    capture: Option<Capture>,
    loader: project::Loader,
    #[cfg(feature = "manifold-experimental")]
    instrument: instrument::State,
    #[cfg(feature = "manifold-experimental")]
    importing_print: Option<instrument::PrintOwner>,
    #[cfg(feature = "manifold-experimental")]
    texture_edit: Option<texture::Edit>,
    #[cfg(feature = "manifold-experimental")]
    presets: Option<presets::Picker>,
    sources: sources::State,
    entry: Option<editor::Entry>,
    revision: u64,
}

impl State {
    fn editing(&self) -> bool {
        #[cfg(feature = "manifold-experimental")]
        if self.texture_edit.is_some() || self.presets.is_some() {
            return true;
        }
        self.entry.is_some()
    }
}

// The tab strip is after the panes in traversal order. Enter the live
// instrument without queuing focus for a future crop or starting a job.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn enter_instrument(s: &Studio, tx: &mut Tx) -> bool {
    let state = &s.grain_panel;
    if state.editing()
        || state.ui.drag.is_some()
        || !state
            .capture
            .as_ref()
            .is_some_and(|c| matches!(c.origin, Origin::Clip { .. }) && c.current(s))
    {
        return false;
    }
    // The offline phrase remains editable even if another keyboard owns
    // the monitor. Reveal the same enabled control that receives focus.
    let target = if instrument::prepare_enabled(s) {
        "grain-prepare"
    } else {
        "grain-phrase"
    };
    tx.scroll_into_view_in("bottom-slot", target);
    tx.focus_in("grain-instrument", target, true);
    tx.instant();
    true
}

struct Capture {
    hints: Option<hints::Hints>,
    original: CloudModel,
    preview: CloudModel,
    sample_rate: u32,
    origin: Origin,
}

enum Origin {
    Reference {
        occurrence: u64,
        frame_index: u64,
    },
    Clip {
        selection: project::Selection,
        name: String,
        crop: frames::History,
        #[cfg(feature = "manifold-experimental")]
        texture: texture::Texture,
    },
}

impl Capture {
    fn current(&self, s: &Studio) -> bool {
        match &self.origin {
            Origin::Reference { .. } => true,
            Origin::Clip { selection, .. } => selection.current(s),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    fixture: String,
    schema: u32,
    sample_rate: u32,
    source: Source,
    scenarios: Vec<Scenario>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    frames: u64,
    channels: u32,
    peak_bins: Peaks,
}

#[derive(Deserialize)]
struct Peaks {
    count: usize,
    bins: Vec<Bin>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bin {
    frame_start: u64,
    frame_end: u64,
    left_min: f32,
    left_max: f32,
    right_min: f32,
    right_max: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scenario {
    name: String,
    voice_occurrence: u64,
    frame_index: u64,
    region_start: f32,
    region_end: f32,
    snapshot_count: usize,
    grains: Vec<Triple>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Triple {
    normalized_position: f32,
    normalized_age: f32,
    envelope: f32,
}

fn capture(json: &str) -> Option<Capture> {
    let data: Fixture = serde_json::from_str(json).ok()?;
    let frames = data.source.frames;
    let bins = data.source.peak_bins;
    // The embedded schema-1 generated stereo source is one second long.
    if data.fixture != "uiw07-granular-cloud"
        || data.schema != 1
        || data.sample_rate != 48_000
        || frames != 48_000
        || data.source.channels != 2
        || bins.count != 96
        || bins.bins.len() != bins.count
    {
        return None;
    }
    let mut peaks = Vec::with_capacity(bins.count);
    for (i, bin) in bins.bins.into_iter().enumerate() {
        if bin.frame_start != i as u64 * frames / bins.count as u64
            || bin.frame_end != (i as u64 + 1) * frames / bins.count as u64
            || bin.left_min > bin.left_max
            || bin.right_min > bin.right_max
        {
            return None;
        }
        // Stereo union, not a downmix: retain the extrema of either channel.
        peaks.push((
            bin.left_min.min(bin.right_min),
            bin.left_max.max(bin.right_max),
        ));
    }
    let scenario = data
        .scenarios
        .into_iter()
        .find(|s| s.name == "nonzero_cloud_strict_crop")?;
    if !(0.0..scenario.region_end).contains(&scenario.region_start)
        || scenario.region_end > 1.
        || scenario.snapshot_count != scenario.grains.len()
        || scenario.snapshot_count > 64
    {
        return None;
    }
    let mut voices = Vec::with_capacity(scenario.snapshot_count);
    for grain in scenario.grains {
        if !(scenario.region_start..scenario.region_end).contains(&grain.normalized_position)
            || !(0.0..=1.0).contains(&grain.normalized_age)
            || !(0.0..=1.0).contains(&grain.envelope)
        {
            return None;
        }
        voices.push(GrainVoice {
            normalized_position: grain.normalized_position,
            normalized_age: grain.normalized_age,
            envelope: grain.envelope,
        });
    }
    let original = CloudModel {
        key: KEY.into(),
        peaks,
        crop_start: scenario.region_start,
        crop_end: scenario.region_end,
        // uiw07_fixture sets controls 0, 1, 9 and 10. Controls 2 and 4
        // stay at the F19 CONTROL_SPECS defaults; never infer from dots.
        position: 0.5,
        spray: 0.2,
        voices,
        frame_count: frames,
        data_revision: 1,
    };
    Some(Capture {
        hints: hints::load(),
        preview: original.clone(),
        original,
        sample_rate: data.sample_rate,
        origin: Origin::Reference {
            occurrence: scenario.voice_occurrence,
            frame_index: scenario.frame_index,
        },
    })
}

/// Open on real source choices. Neither selecting a clip nor opening the
/// workspace authorizes a read; only an explicit load starts verification.
pub(crate) fn load(s: &mut Studio) {
    interrupt(s);
    s.grain_panel.capture = None;
}

fn reference(s: &mut Studio) {
    interrupt(s);
    let state = &mut s.grain_panel;
    state.capture = capture(FIXTURE);
    if let Some(c) = &mut state.capture {
        c.preview.data_revision = state.revision;
    }
}

/// Stop only the live audition on native window deactivation. Crop edits,
/// loading and other transient state stay owned by workspace interruption.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn window_focus(s: &mut Studio, focused: bool) {
    if !focused {
        instrument::interrupt(s);
    }
}

#[cfg(not(feature = "manifold-experimental"))]
pub(crate) fn window_focus(_: &mut Studio, _: bool) {}

/// Call on hide/focus loss. An in-flight read may finish; its result cannot land.
pub(crate) fn interrupt(s: &mut Studio) {
    #[cfg(feature = "manifold-experimental")]
    instrument::interrupt(s);
    let state = &mut s.grain_panel;
    state.ui.drag = None;
    state.entry = None;
    #[cfg(feature = "manifold-experimental")]
    {
        state.texture_edit = None;
        state.presets = None;
    }
    state.revision = state.revision.wrapping_add(1);
    state.loader.cancel();
    if let Some(c) = &mut state.capture {
        c.preview.data_revision = state.revision;
    }
}

#[cfg(feature = "manifold-experimental")]
pub(crate) fn print_pending(s: &Studio) -> bool {
    s.grain_panel.instrument.printing() || s.song.ctl.grain_import_active()
}

/// Reject a stale chooser before publishing a sibling. Save As can commit
/// pending plugin state and advance the document revision; a clip-bound
/// preview cannot be carried across that change by updating its path alone.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn save_as_blocker(s: &Studio) -> Option<&'static str> {
    if print_pending(s) {
        return Some("Wait for the Grain print and import to finish before Save As");
    }
    if !s.grain_preview_edited() {
        return None;
    }
    if s.song.ctl.plugin_changes_pending() {
        return Some("Finish the plugin edit before saving a copy with a Grain preview");
    }
    if !s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s)) {
        return Some("Grain source changed · check the selected clip before Save As");
    }
    None
}

/// Save As publishes a sibling file. Carry the existing verified preview
/// only across a path-only change, never through a replacement document.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn rebind_saved_preview(s: &mut Studio, old_path: &std::path::Path) {
    let Some(capture) = &s.grain_panel.capture else {
        return;
    };
    let Origin::Clip { selection, .. } = &capture.origin else {
        return;
    };
    if selection.path != old_path {
        return;
    }
    let mut updated = selection.clone();
    updated.path = s.song.ctl.source().to_owned();
    if !updated.current(s) {
        return;
    }
    if let Some(Capture {
        origin: Origin::Clip { selection, .. },
        ..
    }) = &mut s.grain_panel.capture
    {
        *selection = updated;
    }
}

#[cfg(feature = "manifold-experimental")]
pub(crate) fn on_print_imported(
    s: &mut Studio,
    track: rizz_core::TrackId,
    clip: rizz_core::ClipId,
) {
    if s.grain_panel.importing_print.take().is_none() {
        return;
    }
    let Some(new_clip) = s.song.doc().track(track).and_then(|t| t.clip(clip)) else {
        return;
    };
    let Ok(recipe) = rizzdaw_rune::controller::manifold::grain_voice::print::recipe::Recipe::recall(
        s.song.doc(),
        new_clip,
    ) else {
        return;
    };
    let media = new_clip.media();
    let revision = s.song.ctl.document_revision();
    let path = s.song.ctl.source().to_owned();
    if let Some(capture) = &mut s.grain_panel.capture
        && let Origin::Clip { selection, .. } = &mut capture.origin
    {
        selection.rebind(
            revision,
            track,
            clip,
            media,
            path,
            std::sync::Arc::new(recipe),
        );
    }
}

/// A second window may receive the decoder result before the primary poll.
/// Recheck the original source and any unpublished draft before consuming it.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn guard_import(s: &mut Studio) -> bool {
    if !s.song.ctl.grain_import_active() {
        s.grain_panel.importing_print = None;
        return false;
    }
    let reason = if !s
        .grain_panel
        .importing_print
        .as_ref()
        .is_some_and(|owner| owner.current(s))
    {
        "target changed"
    } else if let Some(reason) = instrument::edit_conflict(s) {
        reason
    } else {
        return false;
    };
    s.song.ctl.cancel_browser_import();
    s.grain_panel.importing_print = None;
    s.notice = format!("Grain WAV saved in Rune Media · import skipped · {reason}");
    true
}

/// A print can publish even after leaving Compose. Drain that worker without
/// starting a hidden clip read or installing a preview. The original stamp
/// still decides whether to import or disclose the retained WAV.
#[cfg(feature = "manifold-experimental")]
pub(crate) fn poll_background(s: &mut Studio, tx: &mut Tx) -> bool {
    use crate::workspace::{Panel, mounted};
    if !s.grain_panel.instrument.printing() || mounted(s, Panel::Grains) {
        return false;
    }
    let changed = instrument::poll_job(s, tx);
    if changed {
        tx.invalidate_memos_by_prefix("grain-panel");
        tx.instant();
    }
    changed
}

/// Only the visible workspace poll may admit or publish a clip read.
pub(crate) fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    let changed = project::poll(s);
    #[cfg(feature = "manifold-experimental")]
    let changed = instrument::poll(s, tx) || changed;
    if s.grain_panel.loader.waiting() {
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    if changed {
        tx.invalidate_memos_by_prefix("grain-panel");
        tx.instant();
    }
    changed
}

fn reset(s: &mut Studio) {
    interrupt(s);
    if let Some(c) = &mut s.grain_panel.capture {
        if let Origin::Clip {
            crop,
            #[cfg(feature = "manifold-experimental")]
            texture,
            ..
        } = &mut c.origin
        {
            crop.set(crop.bounds);
            #[cfg(feature = "manifold-experimental")]
            {
                *texture = texture::Texture::default();
            }
        }
        c.preview.clone_from(&c.original);
        c.preview.data_revision = s.grain_panel.revision;
    }
}

fn crop(start: f32, end: f32, frames: u64) -> Option<(f32, f32)> {
    let n = frames as f64;
    let a = (f64::from(start) * n).round();
    let b = (f64::from(end) * n).round();
    if !(0.0..=n).contains(&a) || !(a + 2.0..=n).contains(&b) {
        return None;
    }
    Some(((a / n) as f32, (b / n) as f32))
}

impl CloudHost for Studio {
    fn cloud_ui(&self) -> &CloudUi {
        &self.grain_panel.ui
    }

    fn cloud_ui_mut(&mut self) -> &mut CloudUi {
        &mut self.grain_panel.ui
    }

    fn cloud_model(&self, key: &str) -> Option<&CloudModel> {
        if self.grain_panel.editing() {
            return None;
        }
        let c = self.grain_panel.capture.as_ref()?;
        (c.preview.key == key && c.current(self)).then_some(&c.preview)
    }

    fn emit_cloud(&mut self, intent: CloudIntent) {
        if self.grain_panel.editing()
            || !self
                .grain_panel
                .capture
                .as_ref()
                .is_some_and(|c| c.current(self))
        {
            return;
        }
        let Some(c) = &mut self.grain_panel.capture else {
            return;
        };
        let m = &mut c.preview;
        #[cfg(feature = "manifold-experimental")]
        let live = !matches!(intent, CloudIntent::SetCrop { .. });
        match intent {
            CloudIntent::SetPosition { cloud, value, .. }
                if cloud == m.key && value.is_finite() =>
            {
                m.position = value.clamp(0., 1.);
            }
            CloudIntent::SetSpray { cloud, value, .. } if cloud == m.key && value.is_finite() => {
                m.spray = value.clamp(0., 1.);
            }
            CloudIntent::SetCrop {
                cloud, start, end, ..
            } if cloud == m.key => {
                // Keep the editor usable when the handles meet. Quantize to
                // actual frame edges and reject an empty or one-frame region.
                if let Origin::Clip { crop, .. } = &mut c.origin {
                    let Some(span) = crop.bounds.from_cloud(start, end) else {
                        return;
                    };
                    if !crop.set(span) {
                        return;
                    }
                    (m.crop_start, m.crop_end) = span.normalized(crop.bounds);
                } else {
                    let Some(edges) = crop(start, end, m.frame_count) else {
                        return;
                    };
                    (m.crop_start, m.crop_end) = edges;
                }
            }
            _ => return,
        }
        self.grain_panel.ui.drag = None;
        m.voices.clear();
        #[cfg(feature = "manifold-experimental")]
        if live {
            return instrument::controls_changed(self);
        }
        self.grain_panel.revision = self.grain_panel.revision.wrapping_add(1);
        m.data_revision = self.grain_panel.revision;
        #[cfg(feature = "manifold-experimental")]
        instrument::interrupt(self);
    }
}

fn button(
    t: Tokens,
    key: &str,
    face: &str,
    label: &str,
    width: f32,
    action: impl Fn(&mut Studio) + 'static,
) -> El {
    button_tx(t, key, face, label, width, move |s, _| action(s))
}

fn button_tx(
    t: Tokens,
    key: &str,
    face: &str,
    label: &str,
    width: f32,
    action: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    el().key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .size(width, 28.)
        .radius(t.control_radius)
        .fill(t.raised)
        .hover_fill(t.stroke)
        .focusable(true)
        .focus_ring(2., -2., t.accent)
        .center()
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            action(s, tx);
            if s.grain_panel.loader.waiting() {
                tx.wake_after(std::time::Duration::from_millis(16));
            }
            #[cfg(feature = "manifold-experimental")]
            instrument::wake(s, tx);
            tx.instant();
        })
        .child(
            text(face.to_owned())
                .font(LABEL)
                .color(t.text)
                .max_w(width - 6.)
                .truncate(),
        )
}

fn controls(s: &Studio, c: &Capture, m: &CloudModel, t: Tokens, width: f32) -> El {
    let revision = m.data_revision;
    let frames = m.frame_count as f32;
    let mut rows = col().gap(6.).w(width);
    for (i, (target, key, label, value)) in [
        (
            CloudTarget::Position,
            "position",
            "Position",
            format!("{:.2}%", m.position * 100.),
        ),
        (
            CloudTarget::Spray,
            "spray",
            "Spray",
            format!("{:.2}%", m.spray * 100.),
        ),
        (
            CloudTarget::CropStart,
            "start",
            "Start",
            format!("{:.0} fr", m.crop_start * frames),
        ),
        (
            CloudTarget::CropEnd,
            "end",
            "End excl.",
            format!("{:.0} fr", m.crop_end * frames),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if i >= 2
            && let Origin::Clip { crop, .. } = &c.origin
        {
            let edge = if i == 2 {
                frames::Edge::Start
            } else {
                frames::Edge::End
            };
            rows = rows.child(editor::field(s, crop, m, t, width, edge));
            continue;
        }
        let mut line = row()
            .size(width, 28.)
            .gap(4.)
            .center_y()
            .child(text(label).font(LABEL).color(t.secondary).w(width - 160.))
            .child(
                text(value)
                    .key(format!("grain-value-{key}"))
                    .font(NUMBER)
                    .color(t.accent)
                    .w(84.),
            );
        if let Some(hints) = &c.hints {
            line = line.help(hints.help[i].clone());
        } else {
            line = line.help(match target {
                CloudTarget::Position => "Grain center within the crop. Drag on the waveform or step by 1%.",
                _ => "Spray scatters grain starts around Position. At 0% each grain starts in the same place.",
            });
        }
        for (sign, face, delta) in [("less", "−", -0.01), ("more", "+", 0.01)] {
            let cloud_key = m.key.clone();
            line = line.child(button(
                t,
                &format!("grain-{key}-{sign}"),
                face,
                &format!("{label} {sign} by one percent"),
                32.,
                move |s| {
                    cloud::dispatch_cloud(
                        s,
                        CloudAction::Nudge {
                            cloud: cloud_key.clone(),
                            target,
                            delta,
                            revision,
                        },
                    );
                },
            ));
        }
        rows = rows.child(line);
    }
    rows
}

pub(crate) fn view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let Some(c) = s.grain_panel.capture.as_ref().filter(|c| c.current(s)) else {
        return sources::chooser(s, t, w, h);
    };
    #[cfg(feature = "manifold-experimental")]
    if let Some(picker) = &s.grain_panel.presets {
        return presets::view(picker, t, w, h);
    }
    // The snapshot describes only the original parameters. Hide it even
    // during an uncommitted drag; Escape restores it without recomputing it.
    let mut transient;
    let m = if let Origin::Clip { crop, .. } = &c.origin
        && let Some(span) = editor::pending(s, crop)
    {
        transient = c.preview.clone();
        (transient.crop_start, transient.crop_end) = span.normalized(crop.bounds);
        &transient
    } else if let Some(d) = s
        .cloud_ui()
        .drag
        .as_ref()
        .filter(|d| d.cloud == c.preview.key && d.revision == c.preview.data_revision)
    {
        transient = c.preview.clone();
        transient.voices.clear();
        match d.target {
            CloudTarget::Position => transient.position = d.current,
            CloudTarget::Spray => transient.spray = d.current,
            CloudTarget::CropStart | CloudTarget::CropEnd => {
                let (a, b) = if d.target == CloudTarget::CropStart {
                    (d.current, transient.crop_end)
                } else {
                    (transient.crop_start, d.current)
                };
                if let Some(edges) = crop(a, b, transient.frame_count) {
                    (transient.crop_start, transient.crop_end) = edges;
                }
            }
        }
        &transient
    } else {
        &c.preview
    };
    let width = w.max(304.);
    let inner = width - 24.;
    let playable =
        cfg!(feature = "manifold-experimental") && matches!(c.origin, Origin::Clip { .. });
    // Keep audition and print above the fold even in a short split. At
    // 760 × 320 the compact wave and texture share the space below them.
    let compact = playable && inner >= 736. && h < 502.;
    // Share the source line with the dry status only in the shortest splits.
    // Leave the pitch slider and both print buttons reachable at 760 × 320.
    let short = compact && h < 352.;
    let size = if !compact && inner >= 480. && ((inner >= 736. && h >= 312.) || h >= 482.) {
        CloudSize::Standard
    } else {
        CloudSize::Compact
    };
    let (wave_w, wave_h) = size.dimensions();
    let source_w = if compact { 480. } else { wave_w };
    let side = inner >= source_w + 256.;
    let control_w = if side {
        (inner - source_w - 16.).min(320.)
    } else {
        inner.min(480.)
    };
    let wave_row = wave_h + if size == CloudSize::Standard { 28. } else { 0. };
    let body_w = if side {
        source_w + 16. + control_w
    } else {
        control_w.max(wave_w)
    };
    let left = (width - body_w) * 0.5;
    let wave_y = if short { 52. } else { 74. };
    #[cfg(feature = "manifold-experimental")]
    let instrument_y = wave_y;
    #[cfg(feature = "manifold-experimental")]
    let instrument_w = if side { source_w } else { body_w };
    #[cfg(feature = "manifold-experimental")]
    let wave_y = if playable {
        wave_y + instrument::height(instrument_w) + 6.
    } else {
        wave_y
    };
    let controls_x = if side { left + source_w + 16. } else { left };
    let controls_y = if side { 74. } else { wave_y + wave_row + 10. };
    let controls_h = if matches!(c.origin, Origin::Clip { .. }) {
        222.
    } else {
        170.
    };
    let height = (controls_y + controls_h).max(wave_y + wave_row + if short { 0. } else { 10. });
    #[cfg(feature = "manifold-experimental")]
    let (texture_x, texture_y, texture_w) = if compact {
        (left + wave_w + 12., wave_y, source_w - wave_w - 12.)
    } else {
        (left, height, body_w)
    };
    #[cfg(feature = "manifold-experimental")]
    let height = if playable {
        height.max(texture_y + texture::height(texture_w))
    } else {
        height
    };
    #[cfg(feature = "manifold-experimental")]
    let (preset_x, preset_y, height) = if playable && body_w < 664. {
        (left, height + 6., height + 40.)
    } else {
        (left + 266., 0., height)
    };
    let (subtitle, count, detail) = match &c.origin {
        Origin::Reference {
            occurrence,
            frame_index,
        } => {
            let status = if m.voices.is_empty() {
                "Dots hidden"
            } else {
                "Snapshot"
            };
            (
                format!(
                    "Silent F19 snapshot · Sources for project audio · {} Hz · {} frames",
                    c.sample_rate, m.frame_count
                ),
                format!("{} grains captured · {status}", c.original.voices.len()),
                format!("Voice {occurrence} · render frame {frame_index}"),
            )
        }
        Origin::Clip { name, crop, .. } => (
            format!(
                "Verified · {name} · pre-gain · {} Hz · {} native frames · Source {}..{}",
                c.sample_rate, m.frame_count, crop.bounds.start, crop.bounds.end
            ),
            if playable && s.null {
                "Dry audition · Null output (silent)"
            } else if playable {
                "Dry audition · Keys don’t record"
            } else {
                "Pre-gain audio · Drag to set position"
            }
            .into(),
            if playable {
                "Print the phrase for Arrange playback".into()
            } else {
                format!("Source {}..{}", crop.bounds.start, crop.bounds.end)
            },
        ),
    };
    let revision = m.data_revision;
    let mut panel = el()
        .key("grain-panel")
        .size(width, height)
        .min_h(height)
        .min_w(width)
        .fill(t.panel)
        .child(sources::bar(s, t, c).absolute(left, 0.))
        .child(
            text(subtitle.clone())
                .key("grain-source-status")
                .help(subtitle)
                .font(CAPTION)
                .color(t.secondary)
                .w(if short { body_w - 244. } else { body_w })
                .truncate()
                .absolute(left, 30.),
        )
        .child(
            text(count)
                .key("grain-capture-status")
                .font(LABEL)
                .color(t.text)
                .absolute(
                    if short { left + body_w - 236. } else { left },
                    if short { 30. } else { 50. },
                ),
        );
    #[cfg(feature = "manifold-experimental")]
    if let Origin::Clip { texture, .. } = &c.origin {
        let shown = texture::shown(s, *texture);
        panel = panel
            .on_focus_within_change(|s: &mut Studio, within, tx| {
                if !within && s.retire_grain_audition() {
                    tx.instant();
                }
            })
            .child(
                instrument::view(s, t, instrument_w, revision, shown).absolute(left, instrument_y),
            )
            .child(presets::bar(s, t, revision).absolute(preset_x, preset_y))
            .child(texture::view(s, t, texture_w, revision, shown).absolute(texture_x, texture_y));
    }
    panel = panel
        .child(
            el().size(wave_w, wave_h)
                .fill(t.background)
                .absolute(left, wave_y),
        )
        .child(cloud::view(s, cx, t, m, size).absolute(left, wave_y))
        .child(controls(s, c, m, t, control_w).absolute(controls_x, controls_y))
        .child(
            button(
                t,
                "grain-reset",
                "Reset",
                if playable {
                    "Reset crop, position, spray and grain texture"
                } else {
                    "Reset this source preview"
                },
                70.,
                move |s| {
                    if editor::current(s, revision) {
                        reset(s);
                    }
                },
            )
            .absolute(controls_x + control_w - 70., controls_y + 136.),
        );
    if let Origin::Clip { crop, .. } = &c.origin {
        panel = panel.child(
            editor::footer(s, crop, m, t, control_w, c.sample_rate)
                .absolute(controls_x, controls_y + 136.),
        );
    } else {
        panel = panel.child(
            text("Position within crop")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(controls_x, controls_y + 142.),
        );
    }
    if body_w >= 360. {
        panel = panel.child(
            text(if playable { "Grains" } else { "Preview only" })
                .font(LABEL)
                .color(t.accent)
                .absolute(left + body_w - 88., 7.),
        );
    }
    if body_w >= 480. && (!playable || body_w < 664.) {
        panel = panel.child(
            text(if playable {
                "Audition"
            } else {
                c.hints
                    .as_ref()
                    .map_or("Grain preview", |hints| hints.title.as_str())
            })
            .font(SECTION)
            .color(t.text)
            .w(body_w - 364.)
            .truncate()
            .absolute(left + 266., 4.),
        );
    }
    if body_w >= 480. && !short {
        panel = panel.child(
            text(detail)
                .font(CAPTION)
                .color(t.secondary)
                .absolute(left + if playable { 244. } else { body_w - 188. }, 50.),
        );
    }
    if width > w {
        panel = row().size(w, height).min_h(height).scroll_x().child(panel);
    }
    if height > h {
        panel = col().size(w, h).scroll(ScrollSpec::default()).child(panel);
    }
    el().size(w, h).fill(t.panel).child(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::{path::Path, sync::Arc};

    fn studio() -> anyhow::Result<Studio> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        reference(&mut s);
        Ok(s)
    }

    #[test]
    fn generated_stereo_peaks_and_grains_keep_full_buffer_coordinates() {
        let c = capture(FIXTURE).unwrap();
        assert!(matches!(
            c.origin,
            Origin::Reference {
                occurrence: 7,
                frame_index: 4095
            }
        ));
        let m = c.original;
        assert_eq!(m.peaks.len(), 96);
        assert_eq!(m.peaks[0], (-0.34502053, 0.27355477));
        assert_eq!(cloud::crop_frames(&m), Some((12000., 12000.)));
        assert_eq!(m.voices.len(), 9);
        assert_eq!(
            m.voices[0],
            GrainVoice {
                normalized_position: 0.45514426,
                normalized_age: 0.17066666,
                envelope: 0.26097608,
            }
        );
        let mut malformed: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        malformed["scenarios"][0]["snapshotCount"] = 8.into();
        assert!(capture(&malformed.to_string()).is_none());
    }

    #[test]
    fn waveform_and_controls_edit_preview_only_reset_restores_exact_grains() -> anyhow::Result<()> {
        let mut rt = Runtime::new(
            studio()?,
            |s, cx: &mut Cx<Studio>| view(s, cx, 800., 340.),
            (800., 340.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let doc = rt.state.song.doc().clone();
        let original = rt.state.cloud_model(KEY).unwrap().clone();
        let [x, y, w, h] = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("wui-cloud-f19-surface"))
            .unwrap()
            .rect;
        rt.pointer_down(x + w * 0.35, y + h * 0.5);
        rt.frame(0.016);
        assert_eq!(rt.state.cloud_model(KEY), Some(&original));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|t| t.contains("Dots hidden")))
        );
        rt.pointer_move(x + w * 0.4, y + h * 0.5);
        rt.frame(0.016);
        rt.pointer_up(x + w * 0.4, y + h * 0.5);
        rt.frame(0.016);
        let m = rt.state.cloud_model(KEY).unwrap();
        assert!(m.voices.is_empty());
        assert!((m.position - 7200. / 11999.).abs() < 0.001);
        for key in ["grain-spray-more", "grain-start-less", "grain-end-more"] {
            rt.click(key);
            rt.frame(0.016);
        }
        let m = rt.state.cloud_model(KEY).unwrap();
        assert_eq!(cloud::crop_frames(m), Some((11520., 12960.)));
        assert!((m.spray - 0.21).abs() < 0.0001);
        let revision = m.data_revision;
        rt.click("grain-reset");
        rt.frame(0.016);
        cloud::dispatch_cloud(
            &mut rt.state,
            CloudAction::Nudge {
                cloud: KEY.into(),
                target: CloudTarget::Spray,
                delta: 0.1,
                revision,
            },
        );
        let restored = rt.state.cloud_model(KEY).unwrap();
        assert_eq!(restored.voices, original.voices);
        assert_eq!(restored.position, original.position);
        assert_eq!(restored.spray, original.spray);
        assert_eq!(cloud::crop_frames(restored), cloud::crop_frames(&original));
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }
}
