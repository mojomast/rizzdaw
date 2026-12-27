//! Forge instrument pedal. Patch gestures edit one bound VM draft until Apply.
//! Rack macros remain direct controller commands outside the patch editor.

#[path = "forge/adsr.rs"]
mod adsr;
#[path = "forge/audition.rs"]
pub(crate) mod audition;
#[path = "forge/cohesive.rs"]
mod cohesive;
#[path = "forge/controls.rs"]
mod controls;
#[cfg(test)]
#[path = "forge/morph.rs"]
mod morph;
#[path = "forge/shape_display.rs"]
mod shape_display;
#[path = "forge/surface.rs"]
mod surface;

// Adding a Forge track writes Pattern WAVs beside the project.
#[cfg(test)]
pub(crate) fn staged_afterglow() -> anyhow::Result<(rizzdaw_cli::Staging, crate::Score)> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    let project = "Afterglow.rizz.json";
    for file in [project, "break.wav", "sub.wav", "chords.wav", "glass.wav"] {
        std::fs::copy(source.join(file), dir.path().join(file))?;
    }
    let song = crate::Score::load(&dir.path().join(project), true)?;
    Ok((dir, song))
}

pub(crate) fn cancel_entry(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    let key = s.forge.controls.entry.as_ref().map(|(key, _)| *key);
    if let Some(key) = key
        && controls::cancel_entry(s)
    {
        let surface = if s.forge.playable { "play" } else { "deep" };
        dock::focus(s, tx, format!("forge-{surface}-{key}"));
        return true;
    }
    false
}
#[path = "forge/dock.rs"]
mod dock;
#[cfg(test)]
#[path = "forge/edit_keys_journey.rs"]
mod edit_keys_journey;
#[path = "forge/editor.rs"]
mod editor;
#[path = "forge/fresponse.rs"]
mod fresponse;
#[path = "forge/keybed.rs"]
pub(crate) mod keybed;
#[path = "forge/lfosection.rs"]
mod lfosection;
#[path = "forge/macstrip.rs"]
mod macstrip;
#[path = "forge/matrix.rs"]
mod matrix;
#[path = "forge/matrix_inspect.rs"]
mod matrix_inspect;
#[path = "forge/osection.rs"]
mod osection;
#[path = "forge/picker.rs"]
pub(crate) mod picker;
#[path = "forge/playable.rs"]
pub(crate) mod playable;
#[cfg(test)]
#[path = "forge/playable_journey.rs"]
mod playable_journey;
#[cfg(feature = "workspace-experimental")]
#[path = "forge/precision.rs"]
pub(crate) mod precision;
#[path = "forge/preset_save.rs"]
mod preset_save;
#[cfg(test)]
#[path = "forge/synth_flow.rs"]
mod synth_flow;
#[path = "forge/viz.rs"]
mod viz;
#[cfg(feature = "workspace-experimental")]
pub(crate) use viz::oscillator;
#[path = "forge/vsection.rs"]
mod vsection;
use editor::edit;
#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
pub(crate) use editor::prepare_pattern;
pub(super) use editor::{replace_view, select_for_editor};

use rizz_core::TrackId;
use rizz_vm::forge::{Target, control::ControlSection};
use rizzdaw_rune::controller::forge::{self as model, ForgeEdit, ForgeEditPoll};
use rizzdaw_rune::design::{CAPTION, Direction, LABEL, NUMBER, SECTION, Tokens};
use rune::{Color, El, Phase, col, el, row, spacer, text};

use super::{
    Studio,
    art::Style,
    fx::{self, PedalColors},
};

pub struct State {
    pub open: bool,
    editor: Option<editor::Editor>,
    publishing: Option<preset_save::Publication>,
    shape_response: shape_display::Cache,
    #[cfg(feature = "workspace-experimental")]
    precision: precision::State,
    #[cfg(feature = "workspace-experimental")]
    oscillator: oscillator::State,
    controls: controls::State,
    dock_cursor: Option<String>,
    pedal_drag: Option<(PedalControl, crate::precision::Drag)>,
    /// View choice for an open editor session: the playable performance
    /// surface when true, the deep patch editor when false.
    playable: bool,
    /// Preset picker overlay for the playable surface. Session-bound: it is
    /// dropped in poll the moment no editor session exists.
    pub(crate) picker: Option<picker::Picker>,
    /// Armed replacement confirmation: a browser preset choice that would
    /// discard the dirty custom draft, modal until the musician decides.
    pub(crate) replace: Option<editor::Replace>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: true,
            editor: None,
            publishing: None,
            shape_response: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            precision: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            oscillator: Default::default(),
            controls: Default::default(),
            dock_cursor: None,
            pedal_drag: None,
            playable: false,
            picker: None,
            replace: None,
        }
    }
}

pub(super) fn monitor_draft(s: &Studio) -> Option<&rizz_vm::forge::Draft> {
    s.forge
        .editor
        .as_ref()
        .filter(|e| e.current(s))
        .map(|e| &e.draft)
}

pub(super) fn editing(s: &Studio) -> bool {
    s.forge.editor.is_some()
}

pub(super) fn stop_audition(s: &mut Studio) {
    if let Some(editor) = &mut s.forge.editor {
        editor.audition.set_enabled(false);
    }
}
/// A prepared monitor instrument is installed for the open session: live
/// input can sound at any moment independent of the transport, so meter
/// telemetry and repaint cadence must treat the engine as audible.
pub(super) fn monitor_live(s: &Studio) -> bool {
    crate::typing::ready(s)
}

pub(super) fn saving_preset(s: &Studio) -> bool {
    s.forge.publishing.is_some()
        || s.forge
            .editor
            .as_ref()
            .is_some_and(|e| e.preset_save.busy())
}

pub(super) fn pending(s: &Studio) -> bool {
    saving_preset(s)
        || s.song.ctl.forge_edit_active()
        || s.forge.editor.as_ref().is_some_and(editor::Editor::dirty)
        || control_edit_active(s)
}

pub(super) fn dragging_parameter(s: &Studio) -> bool {
    let controls = &s.forge.controls;
    s.forge.pedal_drag.is_some()
        || controls.transaction.is_some()
        || controls.env_drag.is_some()
        || controls.filter_drag.is_some()
}

fn control_edit_active(s: &Studio) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if s.forge.precision.active() {
        return true;
    }
    let controls = &s.forge.controls;
    editing(s)
        && (controls.entry.is_some()
            || controls.transaction.is_some()
            || controls.env_drag.is_some()
            || controls.filter_drag.is_some())
}

/// Adding a track changes the document revision and selects the new track.
/// Don't invalidate a draft, including text that hasn't reached the patch yet.
pub(super) fn can_add_track(s: &mut Studio) -> bool {
    let reason = if s.song.ctl.forge_edit_active() {
        "Wait for the Forge print to finish before adding a track"
    } else if control_edit_active(s) {
        "Finish or cancel the Forge control edit before adding a track"
    } else if pending(s) {
        "Apply or cancel the Forge draft before adding a track"
    } else {
        return true;
    };
    if editing(s) {
        reveal(s);
    }
    s.notice = reason.into();
    false
}

/// Called only after a guarded, synchronous addition actually succeeded.
pub(super) fn track_added(s: &mut Studio) {
    crate::typing::cancel(s);
    s.forge = State {
        open: s.forge.open,
        publishing: s.forge.publishing.take(),
        ..Default::default()
    };
}

pub(super) fn reveal(s: &mut Studio) {
    s.forge.open = true;
    s.switch(crate::Page::Devices);
}

/// Capture/verification entry: open the patch editor on the first track with
/// an enabled native instrument, mirroring the pedal's "Edit patch" press.
pub(super) fn open_first_editor(s: &mut Studio) {
    reveal(s);
    let found = s.song.doc().tracks().iter().find_map(|track| {
        let slot = track.native_instrument()?;
        (slot.enabled && !rizz_engine::freeze::is_frozen(track)).then(|| rizz_vm::forge::Target {
            track: track.id(),
            slot: slot.id,
            revision: s.song.ctl.document_revision(),
        })
    });
    if let Some(target) = found {
        editor::open(s, target, None);
    }
}

/// Capture/verification entry: open the deep editor on the first forge track
/// with the given sound-page group selected.
fn open_first_editor_group(s: &mut Studio, group: usize) {
    open_first_editor(s);
    if s.forge.editor.is_some() {
        s.forge.controls.group = group;
    }
}

/// Capture/verification entry: cohesive ENV1 ADSR section.
pub(super) fn open_first_editor_env1(s: &mut Studio) {
    open_first_editor_group(s, 5);
}

/// Capture/verification entry: cohesive voice section with corrected
/// zero-base modulated glide eligibility.
pub(super) fn open_first_editor_voice(s: &mut Studio) {
    open_first_editor_group(s, 0);
    if let Some(e) = s.forge.editor.as_mut() {
        // Canonical corrected state for capture: base glide at zero with a
        // constant route able to raise it, so the trigger/type lanes read
        // active through modulation eligibility and the status says so.
        let _ = e.draft.set_plain("glide.time", 0.);
        let _ = e.draft.route(
            2,
            Some(
                serde_json::json!({"slot":2,"source":"constant","dest":"glide.time","depth":0.35}),
            ),
        );
    }
}

/// Capture/verification entry: cohesive performance macro strip with seeded
/// matrix topology so source, via and unmapped lane states all render.
pub(super) fn open_first_editor_macros(s: &mut Studio) {
    open_first_editor_group(s, 16);
    if let Some(e) = s.forge.editor.as_mut() {
        let _ = e.draft.route(
            1,
            Some(
                serde_json::json!({"slot":1,"source":"macro1","dest":"filter1.cutoff","depth":0.4}),
            ),
        );
        let _ = e.draft.route(
            2,
            Some(serde_json::json!({"slot":2,"source":"macro1","dest":"osc1.pos","depth":-0.2})),
        );
        let _ = e.draft.route(
            3,
            Some(serde_json::json!({"slot":3,"source":"macro2","via":"env1","dest":"filter1.cutoff","depth":0.5})),
        );
        let _ = e.draft.route(
            4,
            Some(serde_json::json!({"slot":4,"source":"lfo1","via":"macro2","dest":"osc1.pos","depth":0.5})),
        );
    }
}

/// Capture/verification entry: cohesive ENV2 section with the independent
/// target selector, an enabled scoped reset and assigned-route rows — the
/// capture seeds edits and matrix topology so every chrome row is visible.
pub(super) fn open_first_editor_env2(s: &mut Studio) {
    open_first_editor_group(s, 6);
    if let Some(e) = s.forge.editor.as_mut() {
        let _ = e.draft.set_plain("env2.decay", 1.4);
        let _ = e.draft.set_plain("env2.sustain", 0.55);
        let _ = e.draft.route(
            2,
            Some(serde_json::json!({"slot":2,"source":"env2","dest":"osc1.pos","depth":0.35})),
        );
        let _ = e.draft.route(
            3,
            Some(serde_json::json!({"slot":3,"source":"lfo1","via":"env2","dest":"filter1.cutoff","depth":-0.25})),
        );
        let _ = e.draft.set_plain("matrix.2.depth", -0.5);
    }
}

/// Capture/verification entry: cohesive filter 1 response section.
pub(super) fn open_first_editor_filter1(s: &mut Studio) {
    open_first_editor_group(s, 3);
}

/// Capture/verification entry: cohesive modulation matrix page.
pub(super) fn open_first_editor_matrix(s: &mut Studio) {
    open_first_editor(s);
    if let Some(e) = s.forge.editor.as_mut() {
        e.page = editor::Page::Matrix;
    }
}

/// Capture/verification entry: open the deep editor on the Osc 1 group.
pub(super) fn open_first_editor_osc1(s: &mut Studio) {
    open_first_editor_group(s, 1);
}

/// Capture/verification entry: open the deep editor on the LFO 1 group.
pub(super) fn open_first_editor_lfo1(s: &mut Studio) {
    open_first_editor_group(s, 8);
}

/// Capture/verification entry: open the playable surface with the preset
/// picker overlay on the first forge track.
pub(super) fn open_first_picker(s: &mut Studio) {
    open_first_playable(s);
    if s.forge.editor.is_some() && s.forge.picker.is_none() {
        s.forge.picker = Some(picker::Picker::open());
    }
}

/// Capture/verification entry: open the playable surface on the first track
/// with an enabled native instrument, mirroring the pedal's "Play" press.
pub(super) fn open_first_playable(s: &mut Studio) {
    reveal(s);
    let found = s.song.doc().tracks().iter().find_map(|track| {
        let slot = track.native_instrument()?;
        (slot.enabled && !rizz_engine::freeze::is_frozen(track)).then(|| rizz_vm::forge::Target {
            track: track.id(),
            slot: slot.id,
            revision: s.song.ctl.document_revision(),
        })
    });
    if let Some(target) = found {
        if let Some(index) = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == target.track)
        {
            s.select_track(index);
        }
        playable::open(s, target);
    }
}

fn colors() -> PedalColors {
    let enclosure = Color::srgb(0x252049);
    PedalColors {
        enclosure,
        edge: enclosure.mix(Color::BLACK, 0.48),
        accent: Color::srgb(0x9d8cff),
        ink: Color::srgb(0xf2edff),
        metal: Color::srgb(0xa9adb8),
    }
}

fn descriptor(key: &str) -> &'static rizz_dsp::forge::params::Descriptor {
    rizz_dsp::forge::params::DESCRIPTORS
        .iter()
        .find(|d| d.key == key)
        .unwrap_or(&rizz_dsp::forge::params::DESCRIPTORS[0])
}

fn cutoff_readout(normalized: f32) -> String {
    let desc = descriptor("filter1.cutoff");
    let hz = desc.denormalize(f64::from(normalized)).unwrap_or(1000.0);
    if hz >= 1000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

fn shell(label: &str, readout: El, face: El, width: f32, ink: Color) -> El {
    col()
        .items_center()
        .justify_center()
        .w(width)
        .gap(2.0)
        .child(text(label.to_owned()).font(CAPTION).color(ink).max_lines(1))
        .child(face)
        .child(readout)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PedalControl {
    Cutoff(Target),
    Macro(Target, usize),
}

impl PedalControl {
    fn current(self, s: &Studio) -> bool {
        let (Self::Cutoff(target) | Self::Macro(target, _)) = self;
        !s.lost
            && !editing(s)
            && !s.song.ctl.forge_edit_active()
            && s.song.ctl.document_revision() == target.revision
            && s.song.doc().tracks().get(s.track).is_some_and(|track| {
                track.id() == target.track
                    && !rizz_engine::freeze::is_frozen(track)
                    && track
                        .native_instrument()
                        .is_some_and(|slot| slot.enabled && slot.id == target.slot)
            })
    }

    fn preview(self, s: &Studio, base: f32) -> f32 {
        s.forge
            .pedal_drag
            .filter(|(owner, _)| *owner == self)
            .map_or(base, |(_, drag)| drag.position() as f32)
    }

    fn commit(self, s: &mut Studio, value: f32) {
        if !self.current(s) || s.forge.pedal_drag.is_some() {
            return;
        }
        match self {
            Self::Cutoff(target) => open_cutoff(s, target, Some(value)),
            Self::Macro(target, index) => {
                s.run(|c| c.start_forge_edit(target.track, ForgeEdit::SetMacro { index, value }));
            }
        }
    }
}

// Keep the changed parameter in view after the pedal hands off to the draft.
// The Sound page otherwise opens at Voice, hiding the result of the gesture.
fn open_cutoff(s: &mut Studio, target: Target, value: Option<f32>) {
    editor::open(s, target, value);
    if editing(s) {
        s.forge.controls.pedal_session = true;
        s.forge.controls.group = ControlSection::Filter1 as usize;
        s.forge.dock_cursor = Some("forge-deep-filter1.cutoff".into());
    }
}

fn type_cutoff(s: &mut Studio, tx: &mut rune::Tx, target: Target, seed: &str) {
    if !PedalControl::Cutoff(target).current(s) || s.forge.pedal_drag.is_some() {
        return;
    }
    open_cutoff(s, target, None);
    if editing(s) {
        controls::begin_entry(s, tx, "filter1.cutoff", seed);
    }
}

struct ControlSpec {
    t: Tokens,
    colors: PedalColors,
    key: String,
    label: String,
    size: f32,
    value: f32,
    reset: f32,
    enabled: bool,
    owner: PedalControl,
}

fn normalized_control(s: &Studio, spec: ControlSpec) -> El {
    let ControlSpec {
        t,
        colors,
        key,
        label,
        size,
        value,
        reset,
        enabled,
        owner,
    } = spec;
    let (spoken, entry) = match owner {
        PedalControl::Cutoff(_) => (
            cutoff_readout(value),
            " Enter or click the value to type Hz. Apply keeps the patch edit.",
        ),
        PedalControl::Macro(..) => (format!("{:.0}%", value * 100.0), ""),
    };
    let adjusting = s.forge.pedal_drag.is_some_and(|(held, _)| held == owner);
    let control = fx::knob_face(size, value, colors, enabled, false, adjusting, None)
        .key(key.clone())
        .role("slider")
        .label(label.clone())
        .range_value(f64::from(value), 0.0, 1.0)
        .a11y_value(spoken)
        .help(format!(
            "{label}. Drag up or right to increase. Focus to use arrows or wheel. Shift for fine changes. Delete or double-click resets.{entry}"
        ));
    if !enabled {
        return control.disabled(true);
    }
    let step = move |s: &mut Studio, delta: f32, fine: bool| {
        let next = (value + delta / if fine { 1000. } else { 100. }).clamp(0., 1.);
        if next != value {
            owner.commit(s, next);
        }
    };
    control
        .focusable(true)
        .cursor(rune::Cursor::Grab)
        .focus_ring(2., 1., t.text)
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match (&ev.key, owner) {
                (rune::Key::Delete, _) => {
                    if reset != value {
                        owner.commit(s, reset);
                    }
                }
                (rune::Key::Up | rune::Key::Right, _) if ev.mods.shift => step(s, 1., true),
                (rune::Key::Down | rune::Key::Left, _) if ev.mods.shift => step(s, -1., true),
                (rune::Key::Enter, PedalControl::Cutoff(target)) => type_cutoff(s, tx, target, ""),
                (rune::Key::Text(seed), PedalControl::Cutoff(target))
                    if seed.len() == 1
                        && seed.starts_with(|c: char| c.is_ascii_digit() || c == '.') =>
                {
                    type_cutoff(s, tx, target, seed)
                }
                _ => return false,
            }
            tx.instant();
            true
        })
        .on_step(move |s: &mut Studio, delta, _| step(s, delta as f32, false))
        .on_step_limit(move |s: &mut Studio, end, _| {
            owner.commit(s, if end { 1.0 } else { 0.0 });
        })
        .on_set_value(move |s: &mut Studio, v, _| {
            if v.is_finite() {
                owner.commit(s, (v as f32).clamp(0.0, 1.0));
            }
        })
        .on_double_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            if reset != value {
                owner.commit(s, reset);
            }
            tx.instant();
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if tx.focused() != Some(key.as_str())
                || wheel.touch
                || wheel.cancelled
                || wheel.momentum
            {
                return false;
            }
            let Some(ticks) = crate::precision::wheel_ticks(
                wheel.mods,
                wheel.dx,
                wheel.unrouted_dy.unwrap_or(wheel.dy),
                wheel.ticks,
            ) else {
                return false;
            };
            step(s, ticks, wheel.mods.shift);
            tx.instant();
            true
        })
        .on_drag(move |s: &mut Studio, d, tx| {
            if d.phase == Phase::Down {
                d.data = value;
                s.forge.pedal_drag = owner.current(s).then_some((
                    owner,
                    crate::precision::Drag::new(value.into(), crate::precision::ROTARY),
                ));
                tx.instant();
                return;
            }
            // Rune refreshes the handler after each preview frame. `value`
            // can now equal the final preview, or even belong to another
            // track. Only the captured owner and press baseline are stable.
            let Some((held, mut motion)) = s.forge.pedal_drag.take() else {
                return;
            };
            tx.instant();
            if d.cancelled() || held != owner || !owner.current(s) {
                return;
            }
            let Some(position) = motion.pointer(d.dx, d.dy, tx.mods()) else {
                return;
            };
            let next = position as f32;
            if d.phase == Phase::Up {
                if next != d.data {
                    owner.commit(s, next);
                }
            } else {
                s.forge.pedal_drag = Some((owner, motion));
            }
        })
}

enum SwitchSize {
    Bare,
    Compact,
    Full,
}

fn footswitch(
    t: Tokens,
    colors: PedalColors,
    track: TrackId,
    enabled: bool,
    source_label: &'static str,
    movable: bool,
    size: SwitchSize,
) -> El {
    let compact = !matches!(size, SwitchSize::Full);
    let (w, h) = if compact { (60.0, 32.0) } else { (76.0, 44.0) };
    let led = el()
        .size(
            if compact { 8.0 } else { 10.0 },
            if compact { 8.0 } else { 10.0 },
        )
        .radius(if compact { 4.0 } else { 5.0 })
        .fill(if enabled {
            colors.accent
        } else {
            fx::dark(colors.edge, 0.30)
        })
        .shadow(
            0.0,
            if enabled { 13.0 } else { 0.0 },
            colors.accent.alpha(if enabled { 0.82 } else { 0.0 }),
        );
    let cap = if compact { 19.0 } else { 26.0 };
    let switch = el()
        .key("forge-enabled")
        .role("switch")
        .label("Forge enabled")
        .checked(enabled)
        .size(w, h)
        .center()
        .radius(9.0)
        .fill(Color::BLACK.alpha(0.36))
        .border(1.2, colors.edge)
        .shadow(2.0, 6.0, Color::BLACK.alpha(0.38))
        .child(
            el().size(cap, cap)
                .radius(cap / 2.0)
                .fill(if enabled {
                    fx::light(colors.metal, 0.10)
                } else {
                    fx::dark(colors.metal, 0.30)
                })
                .gradient(fx::light(colors.metal, 0.34), fx::dark(colors.metal, 0.42))
                .border(1.0, Color::BLACK.alpha(0.58))
                .shadow(1.0, 3.0, Color::BLACK.alpha(0.45)),
        );
    let switch = if movable {
        switch
            .focusable(true)
            .press_on_return()
            .focus_ring(2., 1., t.text)
            .hover_border(colors.ink)
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                s.run(|c| c.set_forge_enabled(track, !enabled));
                tx.instant();
            })
    } else {
        switch.disabled(true)
    };
    if matches!(size, SwitchSize::Bare) {
        return switch;
    }
    row()
        .center_y()
        .gap(8.0)
        .child(led)
        .child(switch)
        .child(text(source_label).font(CAPTION).color(colors.ink))
}

fn empty_panel(t: Tokens, w: f32, h: f32, message: &'static str) -> El {
    el().size(w, h)
        .fill(t.panel)
        .radius(t.panel_radius)
        .center()
        .child(text(message).font(SECTION).color(t.secondary))
}

pub fn view(s: &Studio, w: f32, h: f32) -> El {
    let t = match s.style {
        Style::Precision => Direction::Precision,
        Style::Instrument => Direction::Instrument,
        Style::Minimal => Direction::Technical,
    }
    .tokens();
    if let Some(editor) = &s.forge.editor {
        return surface::view(s, editor, t, w, h);
    }
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return empty_panel(t, w, h, "Select a track");
    };
    let slot = match model::read_forge_slot(track) {
        Ok(Some(slot)) => slot,
        Ok(None) => return empty_panel(t, w, h, "Select a Forge track or add one in Tracks"),
        Err(_error) => {
            return empty_panel(t, w, h, "Unsupported Forge instrument · original preserved");
        }
    };
    // A tall floating window can still have a narrow inspector beside the
    // browser and pedalboard. The macro bank needs 593 pt at full size.
    let compact = h < 480.0 || w < 660.;
    let colors = colors();
    let locked = rizz_engine::freeze::is_frozen(track);
    let busy = s.song.ctl.forge_edit_active();
    let track_id = track.id();
    let panel = el().size(w, h).fill(t.panel).radius(t.panel_radius);
    let inset = if compact { 6.0 } else { 10.0 };
    let pedal_w = (w - 2.0 * inset)
        .max(1.0)
        .min(if compact { 980.0 } else { 900.0 });
    let pedal_h = (h - 2.0 * inset).clamp(1.0, 640.0);
    let pedal_x = (w - pedal_w) / 2.0;
    let pedal_y = (h - pedal_h) / 2.0;
    let header_h = if compact { 30.0 } else { 38.0 };
    let footer_h = if compact { 34.0 } else { 44.0 };
    let editable = slot.enabled && !slot.opaque && !locked && !busy && !s.lost;
    let status = if locked || slot.opaque {
        "PRINT ONLY"
    } else if busy {
        "PRINTING"
    } else if !slot.enabled {
        "FORGE BYPASSED"
    } else if !editable {
        "EDITING UNAVAILABLE"
    } else {
        "APPLY PATCH / DIRECT MACROS"
    };
    let status_face = text(status)
        .key("forge-pedal-status")
        .role("status")
        .label(status)
        .font(CAPTION)
        .max_lines(1)
        .color(if editable { colors.ink } else { t.warning });
    let target = rizz_vm::forge::Target {
        track: track_id,
        slot: slot.id,
        revision: s.song.ctl.document_revision(),
    };
    let edit_patch = fx::button(
        t,
        "forge-edit",
        "Edit patch",
        82.,
        false,
        editable,
        move |s| editor::open(s, target, None),
    )
    .on_key_preview(move |s: &mut Studio, ev, tx| {
        if !editable
            || ev.key != rune::Key::Enter
            || ev.mods.ctrl
            || ev.mods.alt
            || ev.mods.cmd
            || ev.mods.logo
        {
            return false;
        }
        if !tx.key_repeat() {
            editor::open_from_pedal(s, target);
            tx.instant();
        }
        true
    })
    .press_on_return()
    .h(24.);
    let play_button = fx::button(t, "forge-play", "Play", 48., false, editable, move |s| {
        playable::open(s, target)
    })
    .press_on_return()
    .help("Open the playable performance surface: seven shared controls, presets, audition.")
    .h(24.);
    let live_midi = model::live_midi(track);
    let switch = footswitch(
        t,
        colors,
        track_id,
        slot.enabled,
        if slot.enabled && !slot.opaque {
            "LIVE"
        } else if live_midi {
            "OFF"
        } else {
            "PRINT"
        },
        !locked && !busy,
        if pedal_w < 370. {
            SwitchSize::Bare
        } else if compact {
            SwitchSize::Compact
        } else {
            SwitchSize::Full
        },
    );
    // A single compact row needs 78 + 12 + 8×48 + 7×3 points. Split the
    // bank before shrinking the knobs; labels and hit areas keep their size.
    let split = pedal_w < 524.;
    let stacked = split && pedal_w < 320.;
    let minimum_h = if stacked {
        352.
    } else if split {
        244.
    } else {
        192.
    };
    if pedal_w < 278. || pedal_h < minimum_h {
        // At minimum dock height only one row is visible. Do not create
        // offscreen knobs that still intercept tabs, arrows and wheel input.
        if w < 92. || h < 32. {
            return empty_panel(t, w, h, "Enlarge Devices");
        }
        let mut strip = col()
            .key("forge-pedal")
            .role("group")
            .label("Forge synthesizer instrument")
            .size(w, h)
            .padding(4.)
            .items_center()
            .justify_center()
            .gap(2.)
            .fill(colors.enclosure)
            .radius(8.);
        let mut actions = row()
            .center_y()
            .gap(8.)
            .child(play_button)
            .child(edit_patch);
        let show_rack = w >= 304. && !matches!(s.page, crate::Page::Devices);
        if show_rack {
            actions = actions.child(
                fx::button(t, "forge-show-rack", "Macros", 62., false, true, reveal)
                    .press_on_return()
                    .label("Open full Devices for Forge macros")
                    .h(24.),
            );
        }
        let available = w - if show_rack { 70. } else { 0. };
        if available >= 494. {
            actions = actions.child(status_face);
        } else if h >= 64. && w >= 220. {
            strip = strip.child(status_face);
        }
        if w >= 232. && h >= 40. {
            actions = actions.child(switch);
        }
        return strip.child(actions);
    }

    let preset = model::instrument_name(track)
        .or_else(|| model::patch_preset(&slot.patch_json))
        .unwrap_or_else(|| "Custom patch".into());
    let state = if busy {
        ("Rendering verified print…", t.warning)
    } else if slot.opaque {
        ("Compatibility print / unverified source", t.warning)
    } else if live_midi && slot.enabled {
        ("Live MIDI", colors.accent)
    } else if live_midi {
        ("MIDI silent · switch on to restore LIVE", t.warning)
    } else if slot.enabled {
        ("Live Forge / verified print", colors.accent)
    } else {
        ("Compatibility print / Forge bypassed", t.warning)
    };
    let mut header = row()
        .h(header_h)
        .center_y()
        .gap(if compact { 6.0 } else { 10.0 })
        .child(
            text("RIZZ")
                .font(CAPTION)
                .color(colors.ink.mix(colors.enclosure, 0.25)),
        )
        .child(
            text("FORGE")
                .font(SECTION)
                .color(if slot.enabled { colors.ink } else { t.warning }),
        )
        .child(spacer());
    if pedal_w >= 700. {
        header = header
            .child(
                text(preset.clone())
                    .font(LABEL)
                    .color(colors.accent)
                    .min_w(0.)
                    .truncate()
                    .help_when_truncated(preset),
            )
            .child(text(state.0).font(CAPTION).color(state.1).max_lines(1));
    }
    let header = header.child(play_button).child(edit_patch).child(
        fx::button(
            t,
            "forge-open-inserts",
            "Inserts",
            if compact { 54.0 } else { 64.0 },
            false,
            true,
            |s| {
                s.forge.open = false;
            },
        )
        .press_on_return()
        .h(24.0),
    );

    let base_cutoff =
        model::patch_control(&slot.patch_json, "filter1.cutoff").unwrap_or_else(|| {
            descriptor("filter1.cutoff")
                .normalize(1000.0)
                .unwrap_or(0.5)
        }) as f32;
    let owner = PedalControl::Cutoff(target);
    let cutoff = owner.preview(s, base_cutoff);
    let readout = text(cutoff_readout(cutoff))
        .key("forge-cutoff-readout")
        .font(NUMBER)
        .color(if editable { colors.accent } else { colors.ink })
        .max_lines(1);
    let readout = if editable {
        readout
            .role("button")
            .label("Type filter cutoff in Hz or kHz")
            .help("Drag up/right or wheel · Shift fine · Click Hz to type")
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| type_cutoff(s, tx, target, ""))
            .focusable(false)
    } else {
        readout
    };
    let cutoff_reset = descriptor("filter1.cutoff")
        .normalize(1000.0)
        .unwrap_or(0.5) as f32;
    let hero = shell(
        "CUTOFF",
        readout,
        normalized_control(
            s,
            ControlSpec {
                t,
                colors,
                key: "forge-cutoff".into(),
                label: "Forge filter cutoff".into(),
                size: if compact { 58.0 } else { 104.0 },
                value: cutoff,
                reset: cutoff_reset,
                enabled: editable,
                owner,
            },
        ),
        if compact { 78.0 } else { 132.0 },
        colors.ink,
    );

    let rack = model::forge_rack(track).ok().flatten();
    let macro_row = || {
        row()
            .center_y()
            .justify_center()
            .gap(if compact { 3.0 } else { 7.0 })
    };
    let mut macros = macro_row();
    let mut first_row = None;
    for index in 0..8 {
        if split && index == 4 {
            first_row = Some(macros);
            macros = macro_row();
        }
        let (label, base, mapped) =
            rack.as_ref()
                .map_or((format!("M{}", index + 1), 0.0, false), |rack| {
                    (
                        rack.labels[index].clone(),
                        rack.macros[index],
                        rack.mapped[index],
                    )
                });
        let owner = PedalControl::Macro(target, index);
        let value = owner.preview(s, base);
        let max_label = if compact { 6 } else { 8 };
        let short = if label.len() > max_label {
            format!("M{}", index + 1)
        } else {
            label.clone()
        };
        let ink = if mapped {
            colors.ink
        } else {
            colors.ink.alpha(0.34)
        };
        macros = macros.child(shell(
            &short,
            text(if mapped {
                format!("{:.0}%", value * 100.0)
            } else {
                "—".into()
            })
            .font(NUMBER)
            .color(ink)
            .max_lines(1),
            normalized_control(
                s,
                ControlSpec {
                    t,
                    colors,
                    key: format!("forge-macro-{}", index + 1),
                    label: if label.is_empty() {
                        format!("Forge macro {}", index + 1)
                    } else {
                        format!("Forge macro {label}")
                    },
                    size: if compact { 31.0 } else { 45.0 },
                    value,
                    reset: 0.0,
                    enabled: editable && mapped,
                    owner,
                },
            ),
            if compact { 48.0 } else { 68.0 },
            ink,
        ));
    }

    let macros = match first_row {
        Some(first) => col().items_center().gap(4.).child(first).child(macros),
        None => macros,
    };
    let content = if compact && !stacked {
        row()
            .center_y()
            .justify_center()
            .gap(12.0)
            .child(hero)
            .child(macros)
            .grow(1.0)
            .min_h(0.0)
    } else {
        col()
            .items_center()
            .justify_center()
            .gap(12.0)
            .child(hero)
            .child(macros)
            .grow(1.0)
            .min_h(0.0)
    };

    let source = if live_midi {
        format!("Track: {}", track.name())
    } else if track.clips().len() == 1 {
        track.clips()[0].name().to_owned()
    } else {
        "No single compatibility print".into()
    };
    let mut footer = row().h(footer_h).center_y().gap(8.0);
    if pedal_w >= 470. {
        footer = footer.child(
            text(if live_midi {
                "MIDI SOURCE"
            } else if slot.enabled && !slot.opaque {
                "LIVE SOURCE"
            } else {
                "PRINT SOURCE"
            })
            .font(CAPTION)
            .color(if slot.enabled && !slot.opaque {
                colors.accent
            } else {
                t.warning
            }),
        );
    }
    if pedal_w >= 700. {
        footer = footer.child(
            text(source.clone())
                .font(CAPTION)
                .color(colors.ink.mix(colors.enclosure, 0.20))
                .min_w(0.)
                .truncate()
                .help_when_truncated(source),
        );
    }
    let footer = footer.child(spacer()).child(status_face).child(switch);

    let pedal = col()
        .key("forge-pedal")
        .role("group")
        .label("Forge synthesizer instrument")
        .size(pedal_w, pedal_h)
        .padding(if compact { 8.0 } else { 14.0 })
        .gap(if compact { 3.0 } else { 8.0 })
        .fill(colors.enclosure)
        .gradient(
            fx::light(colors.enclosure, 0.07),
            fx::dark(colors.enclosure, 0.38),
        )
        .radius(if compact { 14.0 } else { 20.0 })
        .border(1.4, colors.edge)
        .shadow(7.0, 22.0, Color::BLACK.alpha(0.48))
        .clip_rounded(if compact { 14.0 } else { 20.0 })
        .child(header)
        // Rune resolves press and double-press *after* drag-up, using the
        // live keyed path. Retire that path on a track, slot or revision
        // change so a held click cannot activate a replacement control.
        // Leaf keys stay stable for keyboard focus and accessibility.
        .child(content.key(format!("forge-pedal-controls-{target:?}")))
        .child(footer)
        .child(fx::screw(7.0, 7.0, colors))
        .child(fx::screw(pedal_w - 15.0, 7.0, colors))
        .child(fx::screw(7.0, pedal_h - 15.0, colors))
        .child(fx::screw(pedal_w - 15.0, pedal_h - 15.0, colors));
    panel.child(pedal.absolute(pedal_x, pedal_y))
}

pub(super) fn output_changed(s: &mut Studio) {
    if let Some(e) = &mut s.forge.editor {
        // Use the same edit + inspection key as poll_audition, even when
        // the last edit has not been observed by a poll yet.
        let revision = editor::explore::audition_revision(e);
        e.audition.output_changed(revision);
    }
}

pub(super) fn revoke_output(s: &mut Studio) {
    if let Some(editor) = &mut s.forge.editor {
        editor.audition.revoke_output();
    }
}

pub fn poll(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    // Visualization tables build off-thread; reap them here so the plot
    // appears without a user gesture, and keep the frames worker-fed.
    let mut viz_landed = false;
    if let Some(e) = &mut s.forge.editor {
        let group = viz::viz_group(s.forge.controls.group).unwrap_or("");
        // Reap only inside maintain: a late stale completion still needs the
        // next wake to schedule its replacement for the visible oscillator.
        viz_landed = if s.forge.playable {
            viz::maintain_sources(&mut e.viz, &e.draft)
        } else {
            viz::maintain(&mut e.viz, &e.draft, group)
        };
    }
    if s.forge.editor.as_ref().is_some_and(|e| e.viz.waiting()) {
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    if viz_landed {
        // Frame tables land off-thread: nothing in the element inputs carries
        // them, so the memoized strip would keep its placeholder forever
        // without an explicit invalidation — the same failure class as the
        // welcome scan repaint.
        tx.invalidate_memos_by_prefix("forge-viz");
    }
    // The picker is session-bound state: no session, no overlay. While it
    // lives, the shared query machine mirrors the host text field.
    if s.forge.editor.is_none() {
        s.forge.picker = None;
    }
    picker::maintain(s);
    // A session whose document moved on must never keep playing: the draft
    // it previews no longer exists in the arrangement. Stopping here covers
    // every view and every input path; the buttons gate on top of this
    // backstop.
    let stale_playing = s
        .forge
        .editor
        .as_ref()
        .is_some_and(|e| !e.current(s) && e.audition.enabled());
    if stale_playing && let Some(e) = &mut s.forge.editor {
        e.audition.set_enabled(false);
    }
    // Currency is computed before the mutable session borrow: once the
    // document moves on, the patch compare calls loaded is no longer loaded,
    // so the inspection must end even though the draft itself never changed.
    let editor_current = s.forge.editor.as_ref().is_some_and(|e| e.current(s));
    if let Some(e) = &mut s.forge.editor {
        // Compare sync runs before anything that reads the session: a newer
        // edit or a reopened revision makes the draft authoritative again.
        // Target errors cannot occur — the machine binds this session's own
        // draft — but a failure must never stall the poll.
        let _ = e.compare.sync(&e.draft);
        if !editor_current && e.compare.comparing() {
            let _ = e.compare.restore(&e.draft);
        }
    }
    let viz = viz_landed;
    let printed = match s.song.ctl.poll_forge_edit() {
        ForgeEditPoll::None => false,
        ForgeEditPoll::Running => {
            tx.wake_after(std::time::Duration::from_millis(16));
            false
        }
        ForgeEditPoll::Finished(Ok(done)) => {
            let submitted = s.forge.editor.as_ref().is_some_and(|e| e.submitted);
            editor::finished(s, Some(done.track));
            let lane = s
                .song
                .doc()
                .tracks()
                .iter()
                .position(|track| track.id() == done.track);
            s.song.reindex();
            if let Some(lane) = lane {
                s.select_clip(lane, 0);
            }
            s.forge.open = true;
            if submitted && !editing(s) {
                tx.focus("forge-edit", true);
            }
            s.notice = format!("{} / verified print ready", done.label);
            s.pending = 6;
            true
        }
        ForgeEditPoll::Finished(Err(error)) => {
            let submitted = s.forge.editor.as_ref().is_some_and(|e| e.submitted);
            editor::finished(s, None);
            if submitted {
                dock::focus(s, tx, editor::retry_key(s));
            }
            s.notice = error;
            s.pending = 6;
            true
        }
    };
    let saved = preset_save::poll(s, tx);
    printed || viz || saved
}

/// Poll once and report a view change independently of the next worker wake.
pub(super) fn poll_audition_redraw(
    s: &mut Studio,
    tx: &mut rune::Tx,
    info: Option<&rizzdaw_rune::controller::Telemetry>,
) -> bool {
    poll_audition(s, tx, info);
    s.forge
        .editor
        .as_mut()
        .is_some_and(|e| e.audition.take_redraw())
}

pub(super) fn poll_audition(
    s: &mut Studio,
    tx: &mut rune::Tx,
    info: Option<&rizzdaw_rune::controller::Telemetry>,
) {
    // A print can replace the document between editor validation and
    // transport sampling. Retire that session before consuming a result.
    let current = s.forge.editor.as_ref().is_some_and(|e| e.current(s));
    if let Some(e) = &mut s.forge.editor {
        if !current {
            e.audition.set_enabled(false);
            if e.compare.comparing() {
                let _ = e.compare.restore(&e.draft);
            }
        }
        // A/B steps and Restore change the sound without editing the draft.
        let revision = editor::explore::audition_revision(e);
        let draft = &e.draft;
        let compare = &mut e.compare;
        let explore = &e.explore;
        let audition = &mut e.audition;
        // The worker input is the whole validated canonical patch through
        // DraftPreview, never the Apply request body: that payload uses JSON
        // null deletions for inherited rate patterns and can misrender a
        // perfectly valid draft. 64 KiB bounded, owned, immutable. Compare
        // preview returns the draft patch outside inspection, so this one
        // path serves both phases.
        let body = || {
            if let Some(patch) = explore.preview() {
                return Some(patch);
            }
            compare
                .preview(draft)
                .ok()
                .and_then(|preview| preview.to_bounded_json().ok())
                .and_then(|bytes| String::from_utf8(bytes).ok())
        };
        let output_allowed = !s.null
            && !s.null_explicit
            && !s.lost
            && info.is_some_and(|t| !t.null_audio && !t.device_lost && !t.status.fault_reset);
        if audition.maintain(body, revision, output_allowed) {
            tx.wake_after(std::time::Duration::from_millis(32));
        }
    }
}
