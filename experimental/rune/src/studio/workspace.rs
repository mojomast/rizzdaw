//! Studio adapter for the first Compose surface. No project state, drafts,
//! audio readers or services live here. Model and chrome share stable IDs.
#[cfg(test)]
#[path = "workspace/capture_audio_tests.rs"]
mod capture_audio_tests;
#[path = "workspace/catalogue.rs"]
mod catalogue;
#[path = "workspace/compose.rs"]
mod compose;
#[cfg(test)]
#[path = "workspace/create_tests.rs"]
mod create_tests;
#[path = "forge/empty.rs"]
mod instrument_notice;
#[path = "workspace/placement.rs"]
mod placement;
#[path = "workspace/recall.rs"]
mod recall;
#[path = "workspace/region.rs"]
mod region;
#[path = "workspace/tabs.rs"]
mod tabs;
use crate::workspace_ui::create_track as add;
use crate::{
    Palette, Studio, automation, forge, layout::BottomTab, notes, typing, workspace_ui as ui,
};
pub use compose::Panel;
pub use recall::restore_startup;
use rizzdaw_rune::controller::Controller;
use rune::{El, ScrollSpec, Tx, col, el, row};

impl Panel {
    fn title(self) -> &'static str {
        match self {
            Self::Notes => "Piano Roll",
            Self::Automation => "Automation",
            Self::Equalizer => "EQ",
            Self::Precision => "ENV 1",
            Self::Grains => "Grain preview",
            #[cfg(feature = "manifold-experimental")]
            Self::Pattern => "Pattern",
            #[cfg(feature = "manifold-experimental")]
            Self::Strings => "Strings",
            Self::Routing => "Mix Map",
            Self::Oscillator => "OSC",
            Self::Audio => "Audio",
            Self::Sounds => "Sounds",
            Self::Drums => "Drums",
            Self::Forge => "Forge",
        }
    }

    fn minimum(self, u: f32, _w: f32) -> (f32, f32) {
        match self {
            Self::Notes => (760. * u, 260. * u),
            Self::Automation => (760. * u, 360. * u),
            // EQ owns its vertical scroll so keyboard reveal reaches the actual pane.
            Self::Equalizer => (760., 0.),
            Self::Precision => (760., 300.),
            Self::Grains => (760., 320.),
            #[cfg(feature = "manifold-experimental")]
            Self::Pattern => (640., 300.),
            #[cfg(feature = "manifold-experimental")]
            Self::Strings => crate::native_part::workspace_minimum(_w),
            Self::Forge => (516., 244.),
            Self::Routing => (570. * u, 318. * u),
            Self::Oscillator => (510., 250.),
            Self::Audio => (680., 260.),
            Self::Sounds => (520., 240.),
            Self::Drums => crate::drums::minimum(u),
        }
    }

    fn render(self, s: &Studio, cx: &mut rune::Cx<Studio>, p: &Palette, w: f32, h: f32) -> El {
        // A bound Forge editor wins even after the selected track changes.
        // Fit notices to the actual pane, before the pedal's scroll minimum.
        if self == Self::Forge && !forge::editing(s) {
            let source = crate::fx::source(s);
            #[cfg(feature = "manifold-experimental")]
            if source == crate::fx::Source::Strings
                && s.workspace.solo.is_none()
                && s.workspace.lower.left() == Self::Strings
                && !forge::pending(s)
                && crate::native_part::score_companion(s)
            {
                // Project the existing grid only in the Strings split. An
                // explicit maximize or another editor never changes tabs.
                if let Some(hint) = crate::native_part::score_companion_hint(s) {
                    return instrument_notice::companion(s, hint, w, h);
                }
                if w >= 420. * p.scale
                    && let Some(score) = crate::native_part::companion_grid(s, p, w, h)
                {
                    return score;
                }
                return Self::Notes.render(s, cx, p, w, h);
            }
            if source != crate::fx::Source::Forge {
                return instrument_notice::view(s, source, w, h);
            }
        }
        let (mw, mh) = self.minimum(p.scale, w);
        let (width, height) = (w.max(mw), h.max(mh));
        let body = match self {
            Self::Notes => crate::art::arrange_mix::notes(s, p, width, height),
            Self::Automation => automation::view(s, p, width, height),
            Self::Equalizer => crate::eq_panel::view(s, cx, width, height),
            Self::Precision => forge::precision::view(s, cx, width, height),
            Self::Grains => crate::grain_panel::view(s, cx, width, height),
            #[cfg(feature = "manifold-experimental")]
            Self::Pattern => crate::pattern_panel::view(s, cx, width, height),
            #[cfg(feature = "manifold-experimental")]
            Self::Strings => crate::native_part::workspace_view(s, cx, width, height),
            Self::Forge => forge::view(s, width, height),
            Self::Routing => crate::routing::workspace_view(s, cx, p, width, height),
            Self::Oscillator => forge::oscillator::view(s, cx, width, height),
            Self::Audio => crate::audio_panel::view(s, cx, width, height),
            Self::Sounds => crate::discovery::view(s, cx, width, height),
            Self::Drums => crate::drums::view(s, p, width, height),
        };
        // Protect the grid and fixed tool rows at high UI zoom.
        let body = body.min_w(width).min_h(height);
        let body = if width > w {
            row().size(w, height).min_h(height).scroll_x().child(body)
        } else {
            body
        };
        if height > h {
            let viewport = col().size(w, h).scroll(ScrollSpec::default());
            if self == Self::Forge {
                viewport.key("compose-forge-scroll").child(body)
            } else {
                viewport.child(body)
            }
        } else {
            body
        }
    }
}

pub struct State {
    enabled: bool,
    lower: compose::Compose,
    chrome: ui::State,
    add_ui: add::CreateTrackUi,
    add_model: add::CreateTrackModel,
    add_session: Option<rizz_core::ProjectId>,
    add_invoker: &'static str,
    solo: Option<Panel>,
    docking: Option<placement::Chooser>,
    move_generation: u64,
    reveal_pane: Option<Panel>,
    dragging: Option<region::Move>,
    focus_search: bool,
    picker: recall::picker::State,
    catalogue: catalogue::State,
    pub(crate) grains_loaded: bool,
}

impl Default for State {
    fn default() -> Self {
        let chrome = ui::State {
            tabs: Panel::EDITORS
                .iter()
                .map(|p| ui::Tab::new(p.key(), p.title()))
                .collect(),
            active: Some(Panel::Notes.key().into()),
            menus: vec![ui::Menu {
                key: "compose".into(),
                label: "Compose".into(),
                items: vec![
                    ui::MenuItem {
                        key: "panels".into(),
                        label: "Find panel…".into(),
                        enabled: true,
                        shortcut_hint: Some("Ctrl+Shift+P".into()),
                    },
                    ui::MenuItem::new("layouts", "Workspace layouts…"),
                    ui::MenuItem::new("save", "Save workspace"),
                    ui::MenuItem::new("restore", "Restore saved layout"),
                    ui::MenuItem::new("reset", "Reset Compose"),
                    ui::MenuItem::new("balance", "Balance editors"),
                    ui::MenuItem::new("move", "Move selected editor"),
                    ui::MenuItem::new("exit", "Return to single editor"),
                ],
            }],
            ..Default::default()
        };
        Self {
            enabled: false,
            lower: Default::default(),
            chrome,
            add_ui: Default::default(),
            add_session: None,
            add_invoker: ADD_TRIGGER,
            add_model: add::CreateTrackModel {
                key: String::new(),
                revision: 1,
                kinds: [
                    ("audio", "Audio"),
                    ("forge", "Forge"),
                    #[cfg(feature = "manifold-experimental")]
                    ("strings", "Plucked Strings"),
                    ("drums", "Drum Rack"),
                ]
                .into_iter()
                .map(|(kind, label)| add::TrackKind {
                    kind: kind.into(),
                    label: label.into(),
                    unavailable_reason: None,
                })
                .collect(),
            },
            solo: None,
            docking: None,
            move_generation: 0,
            reveal_pane: None,
            dragging: None,
            focus_search: false,
            picker: Default::default(),
            catalogue: Default::default(),
            grains_loaded: false,
        }
    }
}

const ADD_TRIGGER: &str = "wui-ct-compose-trigger";

fn retire_chooser(s: &mut Studio) {
    let state = &mut s.workspace;
    state.add_ui.open = false;
    state.add_session = None;
    state.add_invoker = ADD_TRIGGER;
    state.add_model.key.clear();
    state.add_model.revision = state.add_model.revision.wrapping_add(1);
}

fn open_chooser(
    s: &mut Studio,
    tx: &mut Tx,
    session: rizz_core::ProjectId,
    revision: u64,
    invoker: &'static str,
) {
    if !active(s)
        || menu_open(s)
        || s.session_id != session
        || s.workspace.add_model.revision != revision
        || s.prompt.is_some()
        || s.project_path.active()
        || s.workspace.dragging.is_some()
        || s.workspace.lower.previewing()
    {
        return;
    }
    // UIW choices look up a live revision by strip key. Bind the key itself
    // to the invocation so an old press cannot borrow a reopened list's token.
    retire_chooser(s);
    let strip = format!("compose-{session}-{}", s.workspace.add_model.revision);
    s.workspace.add_model.key.clone_from(&strip);
    add::dispatch_create_track(
        s,
        add::CreateTrackAction::Open {
            strip: strip.clone(),
        },
    );
    if s.workspace.add_ui.open {
        s.workspace.add_session = Some(session);
        s.workspace.add_invoker = invoker;
        tx.focus_when_shown(format!("wui-ct-{strip}-popover"), true);
        tx.instant();
    }
}

fn dismiss_chooser(s: &mut Studio, tx: &mut Tx, revision: u64) {
    if !active(s)
        || !s.workspace.add_ui.open
        || s.workspace.add_session != Some(s.session_id)
        || s.workspace.add_model.revision != revision
    {
        return;
    }
    let strip = s.workspace.add_model.key.clone();
    let invoker = s.workspace.add_invoker;
    add::dispatch_create_track(s, add::CreateTrackAction::Close { strip });
    retire_chooser(s);
    tx.focus_when_shown(invoker, true);
    tx.instant();
}

fn create_chooser(
    s: &Studio,
    cx: &mut rune::Cx<Studio>,
    t: crate::design::Tokens,
    show_trigger: bool,
) -> El {
    let revision = s.workspace.add_model.revision;
    let session = s.session_id;
    if s.workspace.add_ui.open {
        // Rune consumes the outside press, including one aimed at another
        // editor action. Keep the real chooser (including its toggle) inside.
        return add::view(s, cx, t, &s.workspace.add_model, s.workspace.add_invoker)
            .fill(t.panel)
            .a11y_modal()
            .modal_tx(true, move |s: &mut Studio, tx| {
                if s.session_id == session {
                    dismiss_chooser(s, tx, revision);
                }
            });
    }
    let trigger = row()
        .key(ADD_TRIGGER)
        .role("button")
        .has_popup(rune::HasPopup::Menu)
        .label("Create track")
        .size(108., 28.)
        .center_y()
        .child(
            rune::text("create track ▾")
                .font(crate::design::CAPTION)
                .color(t.accent),
        );
    let closed = if show_trigger {
        t.interactive(trigger)
            .press_on_return()
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                open_chooser(s, tx, session, revision, ADD_TRIGGER)
            })
    } else {
        // Closing via the popover's own toggle also needs to retire its
        // invocation when the narrow toolbar has no trigger to remount.
        el().key("compose-chooser-closed").size(0., 0.)
    };
    closed.on_mount(move |s: &mut Studio, tx| {
        // The shared toggle can close directly. Retire its key before
        // another invocation; window/session interrupts never take focus.
        if s.workspace.add_session == Some(session)
            && session == s.session_id
            && !s.workspace.add_ui.open
            && s.workspace.add_model.revision == revision
        {
            // The remounted trigger already captured this revision. The
            // next Open advances it; clear only the retired list identity.
            s.workspace.add_session = None;
            s.workspace.add_model.key.clear();
            tx.focus(s.workspace.add_invoker, true);
            s.workspace.add_invoker = ADD_TRIGGER;
        }
    })
}

impl add::CreateTrackHost for Studio {
    fn create_track_ui(&self) -> &add::CreateTrackUi {
        &self.workspace.add_ui
    }
    fn create_track_ui_mut(&mut self) -> &mut add::CreateTrackUi {
        &mut self.workspace.add_ui
    }
    fn create_track_model(&self, key: &str) -> Option<&add::CreateTrackModel> {
        let state = &self.workspace;
        (active(self)
            && !key.is_empty()
            && key == state.add_model.key
            && state
                .add_session
                .is_none_or(|session| session == self.session_id && state.add_ui.open))
        .then_some(&state.add_model)
    }
    fn emit_create_track(&mut self, intent: add::CreateTrackIntent) {
        use crate::tracks::{self, Create};
        let add::CreateTrackIntent::CreateRequested {
            strip,
            kind,
            gesture_id,
        } = intent;
        if !active(self)
            || strip != self.workspace.add_model.key
            || self.workspace.add_session != Some(self.session_id)
            || self.workspace.add_ui.open
            || gesture_id != self.workspace.add_ui.gesture_seq
            || self.prompt.is_some()
            || self.project_path.active()
        {
            return;
        }
        retire_chooser(self);
        let kind = match kind.as_str() {
            "audio" => Create::Audio,
            "forge" => Create::Forge,
            "drums" => Create::Drums,
            #[cfg(feature = "manifold-experimental")]
            "strings" => Create::Strings,
            _ => return,
        };
        tracks::create(self, kind);
    }
}

impl ui::Host for Studio {
    fn target_actions() -> bool {
        false
    }
    fn workspace_ui(&self) -> &ui::State {
        &self.workspace.chrome
    }
    fn workspace_ui_mut(&mut self) -> &mut ui::State {
        &mut self.workspace.chrome
    }
    fn emit(&mut self, intent: ui::Intent) {
        if !active(self) {
            return;
        }
        match intent {
            ui::Intent::ActivateTab { tab } => {
                if let Some(panel) = Panel::from_key(&tab) {
                    show(self, panel, false);
                }
            }
            ui::Intent::MenuAction { menu, item } if menu == "compose" => match item.as_str() {
                "panels" => {
                    let _ = catalogue::open(self, catalogue::Origin::Menu, None);
                }
                "layouts" => recall::picker::open(self),
                "save" => recall::save(self),
                "restore" => recall::restore(self),
                "reset" => recall::reset(self),
                "balance" => self.workspace.lower.balance(),
                "move" => placement::open(self, placement::Origin::Menu),
                "exit" if can_leave(self) => {
                    self.workspace.enabled = false;
                    self.workspace.solo = None;
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// Capture an actual project, matching the first eligible editor's track.
pub fn capture(s: &mut Studio) {
    capture_midi(s, true);
}

fn capture_midi(s: &mut Studio, edit_patch: bool) -> bool {
    let selected = s
        .song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .find_map(|(i, track)| {
            let slot = track.native_instrument()?;
            (slot.enabled && !rizz_engine::freeze::is_frozen(track)).then(|| {
                (
                    i,
                    track
                        .clips()
                        .iter()
                        .position(|clip| Controller::midi_grid(clip).is_ok()),
                )
            })
        });
    let Some((track, Some(clip))) = selected else {
        s.notice = "Compose capture requires editable MIDI on the first Forge track".into();
        return false;
    };
    s.select_clip(track, clip);
    if edit_patch {
        forge::open_first_editor_env1(s);
    }
    s.switch(crate::Page::Arrange);
    s.layout.bottom_tab = BottomTab::Editor;
    s.layout.bottom_open = true;
    s.layout.bottom_height_editor = 420.;
    open(s);
    true
}

pub fn active(s: &Studio) -> bool {
    s.workspace.enabled && !s.layout.float_editor && s.bottom_tab_visible(BottomTab::Editor)
}

/// Navigation commands share the same activation path as the panel tabs.
/// A closed workspace and independent editor windows retain page routing.
pub fn route_editor(s: &mut Studio, page: crate::Page) -> bool {
    if !active(s) {
        return false;
    }
    let panel = match page {
        crate::Page::Automation => Panel::Automation,
        crate::Page::Routing => Panel::Routing,
        crate::Page::Notes => Panel::Notes,
        crate::Page::Drums => Panel::Drums,
        _ => return false,
    };
    activate_editor(s, panel);
    true
}

pub(super) fn activate_editor(s: &mut Studio, panel: Panel) {
    show(s, panel, false);
    s.pending = s.pending.max(1);
}

#[cfg(feature = "manifold-experimental")]
pub(super) fn expand_strings_score(s: &mut Studio) {
    if crate::native_part::score_companion(s)
        && crate::native_part::score_companion_hint(s).is_none()
    {
        show(s, Panel::Notes, true);
    }
}

/// The main poll is the only owner of visual jobs. Leave inactive editors
/// dormant and never acquire device or audio resources from a Rune view.
pub fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    if !active(s) {
        return s.workspace.catalogue.cancel();
    }
    let mut changed = recall::picker::sync(s, tx);
    changed |= catalogue::sync(s, tx);
    // Activating another already-mounted pane need not produce a layout
    // report. Reveal that pane even when the solver's rectangles didn't move.
    if let Some(panel) = s.workspace.reveal_pane.take()
        && s.workspace.solo.is_none()
        && mounted(s, panel)
    {
        tx.scroll_into_view_in("bottom-slot", format!("compose-pane-{}", panel.key()));
        changed = true;
    }
    if s.workspace.add_ui.open && s.workspace.add_session != Some(s.session_id) {
        retire_chooser(s);
        changed = true;
    }
    if s.workspace.solo == Some(Panel::Forge) {
        return changed;
    }
    if mounted(s, Panel::Sounds) {
        if std::mem::take(&mut s.workspace.focus_search) {
            tx.focus_when_shown("discovery-search", true);
            changed = true;
        }
        changed |= crate::discovery::sync(s);
    }
    if mounted(s, Panel::Audio) {
        changed |= crate::audio_panel::sync(s);
    }
    if mounted(s, Panel::Equalizer) {
        changed |= crate::eq_panel::sync(s, tx);
    }
    if mounted(s, Panel::Precision) {
        changed |= forge::precision::sync(s);
    }
    if mounted(s, Panel::Oscillator) {
        changed |= forge::oscillator::sync(s, tx);
    }
    if mounted(s, Panel::Grains) {
        if !s.workspace.grains_loaded {
            load_grains(s);
            changed = true;
        }
        changed |= crate::grain_panel::sync(s, tx);
    }
    #[cfg(feature = "manifold-experimental")]
    {
        if mounted(s, Panel::Pattern) {
            changed |= crate::pattern_panel::sync(s);
        }
        if mounted(s, Panel::Strings) {
            changed |= crate::native_part::workspace_sync(s);
        }
    }
    changed
}

fn load_grains(s: &mut Studio) {
    if !s.workspace.grains_loaded {
        crate::grain_panel::load(s);
        s.workspace.grains_loaded = true;
    }
}

pub fn capture_eq(s: &mut Studio) {
    capture(s);
    show(s, Panel::Equalizer, false);
    crate::eq_panel::prepare_capture(s);
}

pub fn capture_grains(s: &mut Studio) {
    capture(s);
    s.layout.bottom_height_editor = 556.;
    show(s, Panel::Grains, false);
}

pub fn capture_precision(s: &mut Studio) {
    capture(s);
    show(s, Panel::Precision, false);
}

pub fn capture_oscillator(s: &mut Studio) {
    capture(s);
    show(s, Panel::Oscillator, false);
    forge::oscillator::prepare_capture(s);
}

// Match the Audio inspector's native clock, not the sampler's trim limits.
// A pattern or even an empty rack can have resident WAV data and peaks.
fn capture_audio_target(song: &crate::Score) -> Option<(usize, usize)> {
    use rizz_core::{ConstantTempoMap, TimeMap};
    let doc = song.doc();
    for (ti, track) in doc.tracks().iter().enumerate() {
        for (ci, clip) in track.clips().iter().enumerate() {
            if !song.events(clip).is_empty()
                || rizz_engine::freeze::has_pattern(clip)
                || clip.passthrough().as_json().is_some_and(|json| {
                    serde_json::from_str::<serde_json::Value>(json)
                        .is_ok_and(|fields| fields.get("org.rizzdaw.rack").is_some())
                })
            {
                continue;
            }
            let id = clip.media();
            let (Some(media), Some(peaks), Some(pcm)) = (
                doc.media().get(&id),
                song.peaks.get(&id),
                song.ctl.native_audio(id),
            ) else {
                continue;
            };
            if pcm.frames() as u64 == media.length_frames()
                && pcm.sample_rate() == media.native_rate()
                && (1..=2).contains(&pcm.num_channels())
                && pcm.num_channels() == usize::from(peaks.channels())
                && peaks.frames() == media.length_frames()
                && usize::try_from(clip.source_offset().get()).is_ok_and(|n| n < pcm.frames())
                && let Ok(map) = ConstantTempoMap::new(doc.tempo(), pcm.sample_rate())
                && map.ticks_to_samples(clip.end()) > map.ticks_to_samples(clip.start())
            {
                return Some((ti, ci));
            }
        }
    }
    None
}

/// For a capture fixture, import a WAV into Arrange and save, or use
/// `rizzdaw-cli apply Song.rizz recipe.json Capture.rizz` with the action
/// `{"op":"audio","name":"Audio","file":"Source.wav"}` (no rack).
/// Open the resulting project explicitly. A neighboring WAV alone isn't a clip.
pub fn capture_audio(s: &mut Studio) {
    // The demo can be backing a welcome or failed-open relink screen.
    if s.page == crate::Page::Relink || s.welcome.is_some() {
        eprintln!("compose-audio: open the saved project explicitly and resolve missing media");
        return;
    }
    let Some((track, clip)) = capture_audio_target(&s.song) else {
        s.notice = "compose-audio: no usable audio clip. Import a WAV into Arrange and save, \
                    or apply a CLI audio recipe."
            .into();
        eprintln!("{}", s.notice);
        return;
    };
    s.select_clip(track, clip);
    s.switch(crate::Page::Arrange);
    s.layout.float_editor = false;
    s.layout.bottom_tab = BottomTab::Editor;
    s.layout.bottom_open = true;
    s.layout.bottom_height_editor = 420.;
    open(s);
    show(s, Panel::Audio, false);
}

pub fn capture_sounds(s: &mut Studio) {
    if capture_midi(s, false) {
        show(s, Panel::Sounds, false);
    }
}

#[cfg(feature = "manifold-experimental")]
pub fn capture_pattern(s: &mut Studio) {
    capture(s);
    show(s, Panel::Pattern, false);
}

#[cfg(feature = "manifold-experimental")]
pub fn capture_strings(s: &mut Studio) {
    capture(s);
    crate::native_part::capture_strings(s);
    show(s, Panel::Strings, false);
}

pub fn capture_split(s: &mut Studio) {
    use rizz_workspace_model::{DropEdge, DropTarget, DropZoneKind, WindowId};
    capture_eq(s);
    s.layout.bottom_height_editor = 740.;
    if let Some(group) = s.workspace.lower.group_of(Panel::Notes) {
        s.workspace.lower.dock(DropTarget {
            group,
            window: WindowId::MAIN,
            kind: DropZoneKind::Edge(DropEdge::Bottom),
        });
    }
}

pub fn capture_automation(s: &mut Studio) {
    use rizz_core::{BuiltinKind, DeviceKind};
    capture(s);
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return;
    };
    let Some(slot) = track
        .devices()
        .iter()
        .find(|d| matches!(d.kind(), DeviceKind::Builtin(BuiltinKind::Filter)))
    else {
        s.notice = "Sound Design requires a track with Filter automation".into();
        return;
    };
    if let Some((_, desc)) =
        rizz_core::params::find_param(rizz_dsp::builtin_params(BuiltinKind::Filter), "freq_hz")
    {
        s.automation.open_effect(track.id(), slot.id(), desc);
        s.layout.bottom_height_editor = 506.;
        show(s, Panel::Automation, false);
    }
}

pub fn capture_rack(s: &mut Studio) {
    s.switch(crate::Page::Devices);
    s.forge.open = false;
    let selected = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .and_then(|track| track.devices().get(1))
        .map(|d| d.id());
    s.fx.select(selected);
}

pub fn maximized(s: &Studio) -> bool {
    active(s) && s.workspace.solo.is_some()
}

pub fn menu_open(s: &Studio) -> bool {
    active(s)
        && (s.workspace.chrome.open_menu.is_some()
            || s.workspace.picker.visible()
            || s.workspace.catalogue.visible()
            || s.workspace.chrome.overflow_open
            || s.workspace.add_ui.open
            || s.workspace.docking.is_some())
}

/// Global shortcut for the searchable panel catalogue: Ctrl/Cmd+Shift+P
/// while Compose owns the editor slot on the primary window. `studio_key`
/// has already declined modal and text-entry ownership before calling.
pub(crate) fn catalogue_shortcut(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if !active(s)
        || crate::float::Panel::from_window_key(tx.window_key()).is_some()
        || event.key != rune::Key::Command('p')
        || !event.mods.shift
        || event.mods.alt
    {
        return false;
    }
    let return_focus = tx.focused().map(str::to_owned);
    catalogue::open(s, catalogue::Origin::Shortcut, return_focus)
}

/// Root Escape hook: the Studio root previews Escape before a focused search
/// field consumes it, so the modal catalogue claims its own dismissal.
pub(crate) fn catalogue_escape(s: &mut Studio, tx: &mut Tx) -> bool {
    if !s.workspace.catalogue.visible() {
        return false;
    }
    catalogue::dismiss_current(s, tx)
}

/// Only the Studio host owns transient interactions. Move no handlers,
/// staged split transactions or keyboard focus to a new song.
pub fn interrupt(s: &mut Studio) {
    s.workspace.chrome.overflow_open = false;
    retire_chooser(s);
    s.workspace.picker.dismiss();
    s.workspace.catalogue.cancel();
    notes::interrupt_workspace(s);
    s.edit.clear_file_drop();
    automation::compose::interrupt(s);
    crate::audio_panel::interrupt(s);
    crate::discovery::interrupt(s);
    s.workspace.focus_search = false;
    s.workspace.dragging = None;
    forge::precision::interrupt(s);
    forge::oscillator::interrupt(s);
    crate::eq_panel::interrupt(s);
    crate::fx::interrupt_multiband(s);
    crate::grain_panel::interrupt(s);
    s.workspace.chrome.open_menu = None;
    s.workspace.docking = None;
    s.workspace.reveal_pane = None;
    s.workspace.lower.cancel();
}

/// Session replacement retains the solved layout. Rune's primary tree can
/// still have a pointer down or a text field focused in the previous song.
pub(crate) fn project_replaced(s: &mut Studio, tx: &mut Tx) {
    if !active(s) || crate::float::Panel::from_window_key(tx.window_key()).is_some() {
        return;
    }
    tx.cancel_pointer();
    let panel = s.workspace.lower.left();
    s.workspace.chrome.focus = panel.index();
    if tx.focus_within("bottom-slot") || tx.focus_within("compose-layout-popup") {
        // The project loader finishes by focusing Arrangement. Only a user
        // already working in Compose gets a post-mount handoff to its tab.
        s.workspace.picker.applied(s.session_id, false);
    }
}

pub fn escape(s: &mut Studio, tx: &mut Tx) -> bool {
    if !active(s) {
        return false;
    }
    if s.workspace.catalogue.visible() {
        return catalogue::dismiss_current(s, tx);
    }
    if tabs::escape(s, tx) {
        return true;
    }
    if s.workspace.add_ui.open {
        let revision = s.workspace.add_model.revision;
        dismiss_chooser(s, tx, revision);
        return true;
    }
    if let Some(chooser) = s.workspace.docking {
        chooser.cancel(s, tx);
        return true;
    }
    if s.workspace.dragging.is_some() {
        interrupt(s);
        placement::focus_live_trigger(tx);
    } else if menu_open(s) {
        interrupt(s);
        tx.focus("wui-menu-compose", true);
    } else if s.workspace.lower.previewing() {
        s.workspace.lower.cancel();
        tx.focus("compose-divider", true);
    } else if let Some(panel) = s.workspace.solo {
        show(s, panel, false);
        tx.focus(
            if panel == Panel::Forge {
                "compose-forge"
            } else {
                "compose-left"
            },
            true,
        );
    } else {
        return false;
    }
    tx.instant();
    true
}

pub fn mounted(s: &Studio, panel: Panel) -> bool {
    active(s)
        && s.workspace
            .solo
            .map_or_else(|| s.workspace.lower.mounted(panel), |solo| solo == panel)
}

pub fn open(s: &mut Studio) {
    if !s.bottom_tab_visible(BottomTab::Editor) || s.layout.float_editor {
        return;
    }
    s.workspace.enabled = true;
    s.workspace.chrome.active = Some(s.workspace.lower.left().key().into());
    if s.layout.bottom_height_editor < 360. {
        s.layout.set_bottom_tab_height(BottomTab::Editor, 360.);
        s.layout.mark();
    }
}

pub fn can_leave(s: &mut Studio) -> bool {
    if s.automation.active() {
        s.notice = "Finish or discard the automation pass first".into();
        return false;
    }
    if mounted(s, Panel::Forge) {
        typing::cancel(s);
    }
    interrupt(s);
    true
}

fn show(s: &mut Studio, panel: Panel, maximize: bool) {
    if !active(s) || (s.automation.active() && panel != Panel::Automation) {
        return;
    }
    let had_forge = mounted(s, Panel::Forge);
    interrupt(s);
    if panel != Panel::Forge && !s.workspace.lower.activate(panel) {
        return;
    }
    if panel == Panel::Grains {
        load_grains(s);
    }
    if panel == Panel::Precision {
        forge::precision::reveal(s);
    }
    if panel == Panel::Oscillator {
        forge::oscillator::reveal(s);
    }
    if panel == Panel::Audio {
        crate::audio_panel::sync(s);
    }
    if panel == Panel::Sounds {
        crate::discovery::sync(s);
        s.workspace.focus_search = true;
    }
    #[cfg(feature = "manifold-experimental")]
    match panel {
        Panel::Pattern => {
            crate::pattern_panel::sync(s);
        }
        Panel::Strings => {
            crate::native_part::workspace_sync(s);
        }
        _ => {}
    }
    if panel != Panel::Forge {
        s.workspace.chrome.focus = panel.index();
    }
    s.workspace.solo = maximize.then_some(panel);
    if !maximize {
        s.workspace.reveal_pane = Some(panel);
    }
    s.workspace.chrome.active =
        (s.workspace.solo != Some(Panel::Forge)).then(|| s.workspace.lower.left().key().into());
    if had_forge && !mounted(s, Panel::Forge) {
        typing::cancel(s);
    }
}

pub fn view(s: &Studio, cx: &mut rune::Cx<Studio>, p: &Palette, w: f32, h: f32) -> El {
    let chrome = p.preview();
    let t = chrome.tokens;
    let tools = region::toolbar_width(w, p.scale, s.workspace.solo.is_some());
    let bar = 54.0_f32.max(36. * p.scale);
    let room = w - tools - 112.;
    let chooser = room >= 252.;
    let start = if chooser { 224. } else { 108. };
    let strip = tabs::view(s, t, (w - tools - start - 4.).max(1.), bar).on_key_preview(
        move |s: &mut Studio, ev, tx| {
            use rizz_workspace_model::DropEdge;
            #[cfg(feature = "manifold-experimental")]
            if ev.key == rune::Key::Tab
                && !ev.mods.shift
                && !ev.mods.alt
                && !ev.mods.ctrl
                && !ev.mods.cmd
                && !ev.mods.logo
                && tx.focused() == Some("wui-tab-grains")
                && s.workspace.chrome.active.as_deref() == Some(Panel::Grains.key())
                && mounted(s, Panel::Grains)
                && !menu_open(s)
                && !s.automation.active()
                && s.workspace.dragging.is_none()
                && !s.workspace.lower.previewing()
            {
                return crate::grain_panel::enter_instrument(s, tx);
            }
            if !ev.mods.alt
                || ev.mods.ctrl
                || ev.mods.cmd
                || ev.mods.logo
                || tx.text_focused()
                || !active(s)
                || menu_open(s)
                || s.automation.active()
                || s.workspace.solo.is_some()
                || s.workspace.dragging.is_some()
                || s.workspace.lower.previewing()
            {
                return false;
            }
            if ev.key == rune::Key::Enter && !ev.mods.shift {
                let Some(panel) = tx
                    .focused()
                    .and_then(|key| key.strip_prefix("wui-tab-"))
                    .and_then(Panel::from_key)
                else {
                    return false;
                };
                placement::open(s, placement::Origin::Tab(panel));
                tx.instant();
                return true;
            }
            let direction = match ev.key {
                rune::Key::Left => DropEdge::Left,
                rune::Key::Right => DropEdge::Right,
                rune::Key::Up => DropEdge::Top,
                rune::Key::Down => DropEdge::Bottom,
                _ => return false,
            };
            let size = [w, (h - bar).max(1.)];
            let panel = if ev.mods.shift {
                s.workspace
                    .lower
                    .move_direction(size, direction)
                    .then(|| s.workspace.lower.left())
            } else {
                s.workspace.lower.focus_direction(size, direction)
            };
            if let Some(panel) = panel {
                placement::finish(s, panel, tx);
            } else {
                s.notice = "No available editor in this direction".into();
            }
            true
        },
    );
    let header = el()
        .key("bottom-slot")
        .size(w, h)
        .fill(chrome.panel)
        .child(ui::menu::bar(s, t).absolute(4., 4.));
    let mut tree = content(s, cx, p, &chrome, w, h, header).child(strip.absolute(start, 0.));
    if chooser || s.workspace.add_ui.open || s.workspace.add_session.is_some() {
        tree = tree.child(create_chooser(s, cx, t, chooser).absolute(108., 12.));
    }
    let tree = tree.child(ui::menu::overlay(s, t));
    if let Some(chooser) = s.workspace.docking {
        tree.child(chooser.view(s, &chrome, w, h, bar))
    } else if s.workspace.picker.visible() {
        tree.child(recall::picker::overlay(s, cx, w))
    } else if s.workspace.catalogue.visible() {
        tree.child(catalogue::overlay(s, cx, w, h, bar))
    } else {
        tree
    }
}

fn content(
    s: &Studio,
    cx: &mut rune::Cx<Studio>,
    editor: &Palette,
    p: &Palette,
    w: f32,
    h: f32,
    mut tree: El,
) -> El {
    let u = p.scale;
    let y = 54.0_f32.max(36. * u);
    let height = (h - y).max(1.);
    let left = s.workspace.lower.left();
    let solo = s.workspace.solo;
    let mut x = w - if solo.is_some() { 128. * u } else { 264. * u };
    for (key, title, panel) in [
        ("compose-left", "Maximize tab", left),
        ("compose-forge", "Maximize Forge", Panel::Forge),
    ] {
        if solo.is_some_and(|v| v != panel) {
            continue;
        }
        let label = if solo.is_some() {
            "Restore split"
        } else {
            title
        };
        tree = tree.child(
            p.control(
                key,
                label,
                if solo.is_some() { 118. } else { 126. },
                false,
                move |s| show(s, panel, solo.is_none()),
            )
            .disabled(s.automation.active() && panel != Panel::Automation)
            .absolute(x, (y - 28. * u) * 0.5),
        );
        x += 132. * u;
    }
    if let Some(panel) = solo {
        return tree.child(panel.render(s, cx, editor, w, height).absolute(0., y));
    }

    if w >= 760. + 608. * u {
        tree = tree.child(
            p.control_tx(
                catalogue::TRIGGER,
                "Panels",
                96.,
                s.workspace.catalogue.visible(),
                |s, _| {
                    let _ = catalogue::open(s, catalogue::Origin::Toolbar, None);
                },
            )
            .help("Find and open any panel · Ctrl+Shift+P")
            .press_on_return()
            .absolute(w - 602. * u, (y - 28. * u) * 0.5),
        );
    }

    if w >= 760. + 504. * u {
        let mixer = crate::float::Panel::Mixer;
        let label = if mixer.floated(s) {
            "Focus Mixer"
        } else {
            "Float Mixer"
        };
        tree = tree.child(
            p.control_tx(
                "compose-mixer",
                label,
                110.,
                mixer.floated(s),
                move |s, tx| {
                    if active(s) {
                        crate::float::float(s, mixer, tx);
                    }
                },
            )
            .absolute(w - 498. * u, (y - 28. * u) * 0.5),
        );
    }

    if w >= 320. + 384. * u {
        tree = tree.child(
            p.control(
                "compose-move",
                "Move tab",
                80.,
                s.workspace.docking.is_some(),
                |s| placement::open(s, placement::Origin::Toolbar),
            )
            .help("Split or stack an editor · Alt+Enter on a focused tab")
            .press_on_return()
            .disabled(s.automation.active())
            .absolute(w - 380. * u, (y - 28. * u) * 0.5),
        );
        if s.workspace.docking.is_none() {
            tree = tree.child(region::grip(s, p, w, height, y));
        }
    }
    tree.child(region::view(s, cx, editor, w, height).absolute(0., y))
}
