//! The F19 example is a static snapshot. Only verified project audio can
//! feed the optional dry monitor and phrase printer.
use crate::Studio;
use crate::design::{CAPTION, SECTION, Tokens};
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
#[path = "grain_panel/waveform.rs"]
mod waveform;
pub(crate) use project::request as request_clip;
const KEY: &str = "f19";
const BODY: rune::TextStyle = rune::TextStyle::new(14., 550.).lh(16.);

#[derive(Default)]
pub(crate) struct State {
    ui: CloudUi,
    capture: Option<Capture>,
    paused: bool,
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
    replacement: Option<sources::Replacement>,
    entry: Option<editor::Entry>,
    advanced: bool,
    revision: u64,
}

impl State {
    fn editing(&self) -> bool {
        #[cfg(feature = "manifold-experimental")]
        if self.texture_edit.is_some() || self.presets.is_some() {
            return true;
        }
        self.entry.is_some() || self.replacement.is_some()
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

/// Escape returns to the edited preview before closing its workspace.
pub(crate) fn dismiss_replacement(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(decision) = s.grain_panel.replacement else {
        return false;
    };
    decision.keep(s, tx);
    tx.instant();
    true
}

/// Call on hide/focus loss. An in-flight read may finish; its result cannot land.
pub(crate) fn interrupt(s: &mut Studio) {
    #[cfg(feature = "manifold-experimental")]
    instrument::interrupt(s);
    let state = &mut s.grain_panel;
    state.paused = false;
    state.ui.drag = None;
    state.entry = None;
    state.replacement = None;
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
                .font(BODY)
                .color(t.text)
                .max_w(width - 6.)
                .truncate(),
        )
}

fn controls(s: &Studio, c: &Capture, m: &CloudModel, t: Tokens, width: f32) -> El {
    let revision = m.data_revision;
    let mut rows = col().gap(4.).w(width);
    for (i, (target, key, label, value)) in [
        (CloudTarget::Position, "position", "Position", m.position),
        (CloudTarget::Spray, "spray", "Spray", m.spray),
        (CloudTarget::CropStart, "start", "Start", m.crop_start),
        (CloudTarget::CropEnd, "end", "End", m.crop_end),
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
            rows = rows.child(editor::field(s, crop, m, t, width, edge, c.sample_rate));
            continue;
        }
        let mut line = row()
            .size(width, 28.)
            .gap(4.)
            .center_y()
            .child(text(label).font(BODY).color(t.secondary).w(width - 172.))
            .child(if i < 2 {
                waveform::strip(m, t, target, key, label)
            } else {
                text(waveform::time(
                    (f64::from(value) * m.frame_count as f64).round() as u64,
                    c.sample_rate,
                ))
                .key(format!("grain-value-{key}"))
                .font(BODY)
                .color(t.accent)
                .w(96.)
            });
        if let Some(hints) = &c.hints {
            line = line.help(hints.help[i].clone());
        } else {
            line = line.help(match target {
                CloudTarget::Position => "Grain center within the crop. Drag on the waveform or step by 1%.",
                CloudTarget::Spray => "Drag to spread grain starts around Position. The turquoise band shows the spray range within the crop.",
                _ => "Trim the preview by one percent. End is exclusive.",
            });
        }
        for (sign, face, delta) in [("less", "−", -0.01), ("more", "+", 0.01)] {
            let cloud_key = m.key.clone();
            line = line.child(
                button(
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
                )
                .press_on_return(),
            );
        }
        rows = rows.child(line);
    }
    rows
}

pub(crate) fn view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let Some(c) = s.grain_panel.capture.as_ref().filter(|c| c.current(s)) else {
        if let Some((track, _)) = project::paused_source(s) {
            return sources::paused(s, t, w, h, track);
        }
        return sources::chooser(s, t, w, h);
    };
    if let Some(replacement) = s.grain_panel.replacement {
        return replacement.view(s, t, w, h);
    }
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
    let side = inner >= 736.;
    let responsive = side && matches!(c.origin, Origin::Clip { .. });
    let body_w = if responsive {
        inner.min(1280.)
    } else if side {
        inner.min(812.)
    } else {
        inner.min(480.)
    };
    let left = (width - body_w) * 0.5;
    let control_w = if responsive {
        (body_w * 0.28).clamp(244., 320.)
    } else if side {
        body_w - 492.
    } else {
        body_w
    };
    let source_w = if side {
        body_w - control_w - 12.
    } else {
        body_w
    };
    let controls_x = if side { left + source_w + 12. } else { left };
    let short = side && h < 368.;
    let top = if !side {
        80.
    } else if short {
        56.
    } else {
        64.
    };
    let size = if inner >= 480. && (side || h >= 482.) {
        CloudSize::Standard
    } else {
        CloudSize::Compact
    };
    // The 760 × 320 minimum reserves 480 × 152 for keys and print.
    // Narrow single-column splits keep them first so Tab can reveal them.
    #[cfg(feature = "manifold-experimental")]
    let instrument_h = if playable {
        instrument::height(source_w) + 8.
    } else {
        0.
    };
    #[cfg(not(feature = "manifold-experimental"))]
    let instrument_h = 0.;
    let wave_y = if side { top } else { top + instrument_h };
    let handles = if responsive {
        !playable || h >= 502.
    } else {
        size == CloudSize::Standard
    };
    let handle_h = if handles { 28. } else { 0. };
    let (wave_w, wave_h) = if responsive {
        let bottom = if short { 0. } else { 12. };
        (
            source_w,
            (h - top - instrument_h - handle_h - bottom).clamp(104., 440.),
        )
    } else {
        size.dimensions()
    };
    let wave_bottom = wave_y + wave_h + handle_h;
    let controls_y = if side { top } else { wave_bottom + 36. };
    let footer_y = controls_y + 128.;
    let controls_bottom = footer_y + if short { 28. } else { 52. };
    let height = controls_bottom.max(wave_bottom + if side { instrument_h } else { 0. });
    #[cfg(feature = "manifold-experimental")]
    let instrument_y = if side { wave_bottom + 8. } else { top };
    #[cfg(feature = "manifold-experimental")]
    let texture_y = controls_bottom
        + if short {
            4.
        } else if h >= 432. {
            44.
        } else {
            8.
        };
    #[cfg(feature = "manifold-experimental")]
    let height = if playable {
        height.max(texture_y + texture::height(control_w))
    } else {
        height
    };
    #[cfg(feature = "manifold-experimental")]
    let (preset_x, preset_y, height) = if playable && !side {
        (left, height + 12., height + 40.)
    } else {
        (left + body_w - 276., 0., height)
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
                "Silent demo · Choose Sources for project audio".into(),
                format!("{} grains captured · {status}", c.original.voices.len()),
                format!("Silent F19 snapshot · Voice {occurrence} · render frame {frame_index}"),
            )
        }
        Origin::Clip { name, crop, .. } => (
            format!(
                "{name}  ·  Verified  ·  {}",
                waveform::time(m.frame_count, c.sample_rate)
            ),
            if playable && s.lost {
                "Audio output unavailable"
            } else if playable && s.null {
                "Silent output · Dry keys"
            } else if playable {
                "Dry audition · Keys don’t record"
            } else {
                "Preview only · Before gain"
            }
            .into(),
            format!(
                "{name} · Verified before gain · {} Hz · Source frames {} to {} (exclusive)",
                c.sample_rate, crop.bounds.start, crop.bounds.end
            ),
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
            text(subtitle)
                .key("grain-source-status")
                .help(detail)
                .font(SECTION)
                .color(t.text)
                .w(if short && responsive {
                    source_w - 236.
                } else {
                    source_w
                })
                .truncate()
                .absolute(left, if short { 32. } else { 36. }),
        )
        .child(
            text(count)
                .key("grain-capture-status")
                .font(BODY)
                .color(t.secondary)
                .w(control_w)
                .truncate()
                .absolute(
                    controls_x,
                    if !side {
                        60.
                    } else if short {
                        34.
                    } else {
                        38.
                    },
                ),
        )
        .child(
            if responsive {
                waveform::view(s, m, t, c.sample_rate, wave_w, wave_h, handles)
            } else {
                cloud::view(s, cx, t, m, size).fill(t.background)
            }
            .absolute(left, wave_y),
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
            .child(instrument::view(s, t, source_w, revision, shown).absolute(left, instrument_y))
            .child(presets::bar(s, t, revision).absolute(preset_x, preset_y))
            .child(texture::view(s, t, control_w, revision, shown).absolute(controls_x, texture_y));
        if h >= 432. {
            panel = panel.child(
                text("Texture")
                    .font(SECTION)
                    .color(t.text)
                    .absolute(controls_x, texture_y - 28.),
            );
        }
    }
    panel = panel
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
                68.,
                move |s| {
                    if editor::current(s, revision) {
                        reset(s);
                    }
                },
            )
            .press_on_return()
            .absolute(controls_x + control_w - 68., footer_y),
        );
    if let Origin::Clip { crop, .. } = &c.origin {
        let length = editor::shown(crop, m).frames();
        let duration = if s.grain_panel.advanced {
            format!(
                "{length} fr · {:.3} ms",
                length as f64 * 1000. / f64::from(c.sample_rate)
            )
        } else {
            format!("Crop  ·  {}", waveform::time(length, c.sample_rate))
        };
        panel = panel
            .child(editor::footer(s, crop, m, t).absolute(controls_x, footer_y))
            .child(
                text(duration.clone())
                    .key("grain-crop-length")
                    .help(duration)
                    .font(BODY)
                    .color(t.accent)
                    .w(if side { body_w - 552. } else { body_w })
                    .truncate()
                    .absolute(
                        if side { left + 268. } else { left },
                        if side { 6. } else { wave_bottom + 8. },
                    ),
            );
        if !short {
            panel = panel
                .child(editor::hint(s, crop, t, control_w).absolute(controls_x, footer_y + 36.));
        } else {
            panel =
                panel.child(editor::hint(s, crop, t, 228.).absolute(left + source_w - 228., 34.));
        }
    } else {
        panel = panel.child(
            text("Position within crop")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(controls_x, footer_y + 6.),
        );
    }
    if body_w >= 480. && matches!(c.origin, Origin::Reference { .. }) {
        panel = panel.child(
            text(
                c.hints
                    .as_ref()
                    .map_or("Grain preview", |hints| hints.title.as_str()),
            )
            .font(SECTION)
            .color(t.text)
            .w(body_w - 268.)
            .truncate()
            .absolute(left + 268., 4.),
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
