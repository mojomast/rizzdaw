//! Studio command search. Keep text focus in the field while browsing results.
use super::{
    Page, Palette, Studio,
    edit::LoopAction,
    session,
    tracks::{self, Create},
};
use rune::{AutoComplete, El, HasPopup, Key, TextEdit, TextStyle, Tx, el, text_input};
use std::borrow::Cow;

#[path = "commands/keymap.rs"]
mod keymap;
#[path = "commands/preferences.rs"]
mod preferences;
use crate::art::theme::Theme;
use keymap::{Chord, Chord::Alt, Chord::Primary, Profile};
use preferences::{keyboard, semantic};

pub(super) const PRIMARY: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};
pub(super) const SETTINGS_KEYS: &str = if cfg!(target_os = "macos") {
    "Ctrl+,"
} else {
    ""
};

/// Only translate authored hints for Rune's primary modifier. Never apply
/// this to a whole menu label (which can contain filenames or track names).
pub(super) fn shortcut(hint: &'static str) -> Cow<'static, str> {
    localize(hint.into())
}

fn localize(hint: Cow<'static, str>) -> Cow<'static, str> {
    #[cfg(target_os = "macos")]
    if hint.contains("Ctrl+") {
        return hint.replace("Ctrl+", "Cmd+").into();
    }
    hint
}

pub struct State {
    profile: Profile,
    open: bool,
    query: TextEdit,
    selected: usize,
    wheel: f32,
}

impl Default for State {
    fn default() -> Self {
        let profile = if cfg!(test) {
            Profile::default()
        } else {
            let (profile, saved) = preferences::load(&crate::AppPaths::local().local);
            crate::art::theme::set_saved(saved);
            profile
        };
        Self {
            profile,
            open: false,
            query: TextEdit::default(),
            selected: 0,
            wheel: 0.,
        }
    }
}

pub fn open(s: &mut Studio) {
    if s.prompt.is_none() {
        s.menus.close();
        s.commands.open = true;
        s.commands.query = TextEdit::default();
        s.commands.selected = 0;
        s.commands.wheel = 0.;
    }
}

impl State {
    pub(super) fn navigation(&self, event: &rune::KeyEvent, tx: &Tx) -> Option<Page> {
        self.profile.destination(
            event,
            crate::float::Panel::from_window_key(tx.window_key()).is_some(),
        )
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    fn results(&self) -> Vec<usize> {
        let query = self.query.text.to_ascii_lowercase();
        // Keep accepting the canonical spelling as well as the displayed one.
        #[cfg(target_os = "macos")]
        let query = query.replace("cmd", "ctrl");
        COMMANDS
            .iter()
            .enumerate()
            .filter_map(|(i, &(name, keys, action))| {
                let keys = self.profile.hint(action, keys);
                let mut text = format!("{name} {keys}").to_ascii_lowercase();
                // Short menu labels should not cost the palette its synonyms.
                text.push_str(match name {
                    PLAY_STOP | PLAY_PAUSE => " playback",
                    OPEN_NOTES => " piano roll",
                    OPEN_SAMPLER => " an audio clip",
                    #[cfg(feature = "workspace-experimental")]
                    OPEN_GRAINS => " grains sample tool audio clip",
                    #[cfg(all(
                        feature = "workspace-experimental",
                        feature = "manifold-experimental"
                    ))]
                    OPEN_STRINGS => " editor bowed presets",
                    #[cfg(feature = "manifold-experimental")]
                    ADD_STRINGS => " editable native part plucked bowed instrument",
                    _ => "",
                });
                query
                    .split_whitespace()
                    .all(|word| text.contains(word))
                    .then_some(i)
            })
            .collect()
    }

    fn step(&mut self, delta: isize) {
        let last = self.results().len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }
}

// Keep both verbs searchable even when only one is the current action.
pub(super) const PLAY_STOP: &str = "Play / stop";
pub(super) const PLAY_PAUSE: &str = "Play / pause";

// Shared with Arrange and the application menus. Only Add creates a new lane.
pub(super) const ADD_AUDIO: &str = "Add audio track";
pub(super) const ADD_FORGE: &str = "Add Forge instrument track";
pub(super) const ADD_DRUMS: &str = "Add Drum Rack track";
pub(super) const ADD_RETURN: &str = "Add empty Return bus";
#[cfg(feature = "manifold-experimental")]
pub(super) const ADD_STRINGS: &str = "Add Strings track · Pluck/Bow";
pub(super) const OPEN_NOTES: &str = "Open MIDI notes";
pub(super) const OPEN_SAMPLER: &str = "Open Sampler · slice";
#[cfg(feature = "workspace-experimental")]
pub(super) const OPEN_FORGE: &str = "Open Forge";
#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
pub(super) const OPEN_STRINGS: &str = "Open Strings · Bow pressure";
#[cfg(feature = "workspace-experimental")]
pub(super) const OPEN_GRAINS: &str = if cfg!(feature = "manifold-experimental") {
    "Open Granular · audio → print"
} else {
    "Open Granular · audio preview"
};

pub(super) fn playback_name(name: &'static str, playing: bool) -> &'static str {
    match (name, playing) {
        (PLAY_STOP, true) => "Stop playback",
        (PLAY_PAUSE, true) => "Pause playback",
        _ => name,
    }
}

#[derive(Clone, Copy)]
enum Action {
    Show(Page),
    Navigate(Page, &'static [Chord]),
    Add(Create),
    Edit(&'static str),
    Run(fn(&mut Studio, &mut Tx)),
}
use Action::{Add, Edit, Navigate, Run, Show};

const COMMANDS: &[(&str, &str, Action)] = &[
    (PLAY_STOP, "Space", Run(|s, _| s.play_stop())),
    (PLAY_PAUSE, "Shift+Space", Run(|s, _| s.toggle())),
    ("Return to start", "Home", Run(|s, _| s.seek(0))),
    ("Undo", "Ctrl+Z", Run(|s, _| s.undo())),
    ("Redo", "Ctrl+Y / Ctrl+Shift+Z", Run(|s, _| s.redo())),
    ("Save project", "Ctrl+S", Run(|s, tx| s.save_current(tx))),
    ("Collect project and media…", "", Run(super::collect::start)),
    (
        "Collect to folder path…",
        "",
        Run(super::collect::start_path),
    ),
    (
        "Save as…",
        "Ctrl+Shift+S",
        Run(|s, tx| session::save_dialog(s, tx, false)),
    ),
    (
        "New project…",
        "Ctrl+N",
        Run(|s, tx| session::save_dialog(s, tx, true)),
    ),
    ("Open project…", "Ctrl+O", Run(session::open)),
    (
        "Import audio WAV / FLAC / MP3…",
        "Ctrl+I",
        Run(session::import_dialog),
    ),
    (
        "Export WAV / output",
        "",
        Navigate(Page::Output, &[Primary(8)]),
    ),
    ("Arrange", "", Navigate(Page::Arrange, &[Primary(1)])),
    #[cfg(feature = "workspace-experimental")]
    ("Open Compose workspace", "", Run(|s, _| open_compose(s))),
    #[cfg(feature = "workspace-experimental")]
    (OPEN_FORGE, "", Run(open_forge)),
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    (OPEN_STRINGS, "", Run(open_strings)),
    ("Mixer", "Ctrl+2", Show(Page::Mixer)),
    ("Devices / effects", "Ctrl+3", Show(Page::Devices)),
    ("Edit clips", "", Navigate(Page::Edit, &[Primary(4)])),
    (
        "Edit selected clip",
        "Ctrl+E",
        Run(|s, _| s.edit_selected()),
    ),
    (OPEN_NOTES, "", Navigate(Page::Notes, &[Primary(5), Alt(1)])),
    (
        "Drums / step sequencer",
        "",
        Navigate(Page::Drums, &[Primary(6), Alt(2)]),
    ),
    ("Toggle browser", "Ctrl+7", Run(Studio::toggle_browser)),
    (
        "Toggle follow playhead",
        "",
        Run(|s, _| {
            s.follow = !s.follow;
            s.notice = if s.follow {
                "Playhead follow on"
            } else {
                "Playhead follow off"
            }
            .into();
        }),
    ),
    ("Routing", "", Show(Page::Routing)),
    (OPEN_SAMPLER, "", Navigate(Page::Sampler, &[Alt(3)])),
    (
        "Open in sampler",
        "",
        Run(crate::sampler::arrangement::open_selected),
    ),
    (
        "Slice to pads",
        "",
        Run(crate::sampler::arrangement::slice_to_pads),
    ),
    (
        "Slice audio in Arrangement",
        "",
        Run(|s, _| crate::timeline_tools::show(s, crate::timeline_tools::Tool::Sampler)),
    ),
    (
        "Browse Sounds in Arrangement",
        "",
        Run(|s, _| crate::timeline_tools::show(s, crate::timeline_tools::Tool::Sounds)),
    ),
    (
        "Loop selection in Arrangement",
        "",
        Run(|s, _| crate::timeline_tools::loop_range(s)),
    ),
    #[cfg(feature = "workspace-experimental")]
    (OPEN_GRAINS, "", Run(open_grains)),
    (
        "Crossfade selected overlap",
        "",
        Run(|s, _| super::comp::crossfade(s)),
    ),
    (
        "Toggle automatic crossfades",
        "",
        Run(|s, _| super::comp::toggle_auto(s)),
    ),
    ("Import MIDI file", "", Run(super::notes::import)),
    (
        "Compare alternate MIDI takes",
        "",
        Run(|s, _| super::takes::open(s)),
    ),
    ("Add 1-bar MIDI clip", "", Run(|s, _| add_pattern(s, 1))),
    ("Add 4-bar MIDI clip", "", Run(|s, _| add_pattern(s, 4))),
    ("Add 8-bar MIDI clip", "", Run(|s, _| add_pattern(s, 8))),
    ("Add 16-bar MIDI clip", "", Run(|s, _| add_pattern(s, 16))),
    ("Export MIDI file", "", Run(super::notes::export)),
    (
        "Toggle bottom panel",
        "Tab",
        Run(|s, _| super::bottom::toggle(s)),
    ),
    (
        "Help / keyboard shortcuts",
        "",
        Run(|s, _| super::dock::help(s)),
    ),
    ("Style gallery", "", Run(|s, _| super::dock::styles(s))),
    (
        "Developer diagnostics overlay",
        "F12",
        Run(|s, _| super::dock::diagnostics(s)),
    ),
    (
        "Agent Link / local pairing",
        "",
        Run(|s, _| super::link::show(s)),
    ),
    (
        "Disconnect Agent Link",
        "Ctrl+Alt+D",
        Run(|s, _| super::link::disconnect(s)),
    ),
    (
        "Ideas / recipe preview",
        "",
        Navigate(Page::Ideas, &[Alt(6)]),
    ),
    (
        "Settings / audio output / About",
        SETTINGS_KEYS,
        Show(Page::Settings),
    ),
    (
        "Toggle reduced motion",
        "",
        Run(|s, _| super::settings::motion(s)),
    ),
    (
        "Toggle song overview",
        "",
        Run(|s, _| super::settings::overview(s)),
    ),
    ("Tracks / rename / color / lock", "", Show(Page::Tracks)),
    (
        "Record audio / takes",
        "",
        Navigate(Page::Record, &[Alt(4)]),
    ),
    (
        "Consolidate selected clips",
        "Ctrl+J",
        Run(|s, _| super::bounce::consolidate(s)),
    ),
    ("Plugins / scan CLAP and VST3", "", Show(Page::Plugins)),
    ("Automation / effect lanes", "", Show(Page::Automation)),
    ("Stretch / pitch / reverse", "", Show(Page::Stretch)),
    ("Bounce / consolidate / print", "", Show(Page::Bounce)),
    ("Comp takes / crossfade", "", Show(Page::Comp)),
    ("Relink missing media", "", Show(Page::Relink)),
    (ADD_AUDIO, "", Add(Create::Audio)),
    (ADD_FORGE, "", Add(Create::Forge)),
    (ADD_DRUMS, "", Add(Create::Drums)),
    #[cfg(feature = "manifold-experimental")]
    (ADD_STRINGS, "", Add(Create::Strings)),
    (ADD_RETURN, "", Run(add_return)),
    ("Move track up", "", Edit("track-up")),
    ("Move track down", "", Edit("track-down")),
    ("Freeze track", "", Run(|s, _| s.freeze_track())),
    ("Thaw / unfreeze track", "", Run(|s, _| s.thaw_track())),
    ("Copy clip", "Ctrl+C", Edit("copy")),
    ("Cut clip", "Ctrl+X", Edit("cut")),
    ("Paste clip at playhead", "Ctrl+V", Edit("paste")),
    ("Select all clips", "Ctrl+A", Edit("select-all")),
    ("Duplicate clip", "Ctrl+D", Edit("duplicate")),
    ("Delete clip", "Delete", Edit("delete")),
    ("Split clip at playhead", "S", Edit("split")),
    ("Toggle loop", "L", Edit("loop")),
    ("Loop selected clip", "", Edit("loop-clip")),
    (
        "Move loop back by one length",
        "",
        Run(|s, _| s.rehearse(LoopAction::Back)),
    ),
    (
        "Move loop forward by one length",
        "",
        Run(|s, _| s.rehearse(LoopAction::Forward)),
    ),
    (
        "Jump to loop start",
        "",
        Run(|s, _| s.rehearse(LoopAction::Jump)),
    ),
    ("Loop 1 bar", "", Edit("loop-1")),
    ("Loop 2 bars", "", Edit("loop-2")),
    ("Loop 4 bars", "", Edit("loop-4")),
    ("Loop 8 bars", "", Edit("loop-8")),
    ("Increase tempo (BPM)", "", Edit("tempo-up")),
    ("Decrease tempo (BPM)", "", Edit("tempo-down")),
    ("Cycle edit grid step", "", Edit("step")),
    ("Move clip left", "", Edit("left")),
    ("Move clip right", "", Edit("right")),
    ("Trim clip start earlier", "", Edit("start-earlier")),
    ("Trim clip start later", "", Edit("start-later")),
    ("Trim clip end earlier", "", Edit("end-earlier")),
    ("Trim clip end later", "", Edit("end-later")),
    ("Extend clip fade in", "", Edit("fade-in")),
    ("Extend clip fade out", "", Edit("fade-out")),
    ("Reset clip fades", "", Edit("reset-fades")),
    ("Toggle clip fade curve", "", Edit("curve")),
    (
        "Toggle clip editor panel",
        "I",
        Run(|s, _| super::bottom::select_keep_editor(s)),
    ),
    (
        "Zoom in",
        "Ctrl++",
        Run(|s, _| {
            s.switch(Page::Arrange);
            s.zoom_at(true, None);
        }),
    ),
    (
        "Zoom out",
        "Ctrl+-",
        Run(|s, _| {
            s.switch(Page::Arrange);
            s.zoom_at(false, None);
        }),
    ),
    (
        "Reset zoom / fit song",
        "Ctrl+0",
        Run(|s, _| {
            s.switch(Page::Arrange);
            s.zoom = 1;
            s.left = 0.;
        }),
    ),
    (
        "Keyboard profile: Producer (session)",
        "",
        Run(|s, _| {
            s.commands.profile = Profile::producer();
            s.notice = "Producer: Alt+1 Drums · Alt+2 Notes".into();
        }),
    ),
    (
        "Keyboard profile: Factory (session)",
        "",
        Run(|s, _| {
            s.commands.profile = Profile::default();
            s.notice = "Factory: Alt+1 Notes · Alt+2 Drums".into();
        }),
    ),
    (
        "Keyboard profile: Producer (remember)",
        "",
        Run(|s, _| keyboard(s, true)),
    ),
    (
        "Keyboard profile: Reset to Factory",
        "",
        Run(|s, _| keyboard(s, false)),
    ),
    (
        "Semantic theme: Studio Dark (remember)",
        "",
        Run(|s, _| semantic(s, Some(Theme::StudioDark))),
    ),
    (
        "Semantic theme: Midnight (remember)",
        "",
        Run(|s, _| semantic(s, Some(Theme::Midnight))),
    ),
    (
        "Semantic theme: Graphite (remember)",
        "",
        Run(|s, _| semantic(s, Some(Theme::Graphite))),
    ),
    (
        "Semantic theme: High Contrast (remember)",
        "",
        Run(|s, _| semantic(s, Some(Theme::HighContrast))),
    ),
    (
        "Semantic theme: Light Studio (remember)",
        "",
        Run(|s, _| semantic(s, Some(Theme::LightStudio))),
    ),
    (
        "Semantic theme: Reset to Direction",
        "",
        Run(|s, _| semantic(s, None)),
    ),
];

#[cfg(feature = "workspace-experimental")]
fn focus_tab(s: &Studio, tx: &mut Tx, panel: crate::workspace::Panel) {
    // Activation moves Compose's roving window. Hand the keyboard to that
    // same tab, not a previously focused control behind the palette.
    if crate::workspace::mounted(s, panel) {
        tx.focus(format!("wui-tab-{}", panel.key()), tx.focus_visible());
    }
}

#[cfg(feature = "workspace-experimental")]
pub(super) fn open_forge(s: &mut Studio, tx: &mut Tx) {
    use crate::workspace::{self, Panel};
    open_compose(s);
    if !workspace::active(s) || s.automation.active() {
        return;
    }
    // Forge is the pinned sound pane. Let it resolve the bound editor or
    // selected source, just as Find panel does, without picking another track.
    workspace::activate_editor(s, Panel::Forge);
    if workspace::mounted(s, Panel::Forge) {
        tx.focus_when_shown("compose-forge", true);
        if !crate::forge::editing(s) && crate::fx::source(s) != crate::fx::Source::Forge {
            s.notice = "Forge controls are available on Forge tracks in Arrange".into();
        }
    }
}

#[cfg(feature = "workspace-experimental")]
pub(super) fn open_grains(s: &mut Studio, tx: &mut Tx) {
    open_compose(s);
    if crate::workspace::active(s) && !s.automation.active() {
        crate::workspace::activate_editor(s, crate::workspace::Panel::Grains);
        focus_tab(s, tx, crate::workspace::Panel::Grains);
    }
}

#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
pub(super) fn open_strings(s: &mut Studio, tx: &mut Tx) {
    open_compose(s);
    if crate::workspace::active(s) && !s.automation.active() {
        crate::native_part::open_editor(s);
        focus_tab(s, tx, crate::workspace::Panel::Strings);
    }
}

#[cfg(feature = "workspace-experimental")]
fn open_compose(s: &mut Studio) {
    use crate::layout::BottomTab;
    if s.automation.active() {
        s.notice = "Finish or discard the automation pass first".into();
        return;
    }
    if s.layout.float_editor {
        s.notice = "Dock the floating Editor before opening Compose".into();
        return;
    }
    if crate::workspace::active(s) {
        return;
    }
    // bottom::select zooms an already selected tab. Opening Compose should
    // instead keep the current arrangement visible, even on a second press.
    if !s.layout.bottom_open || s.layout.bottom_tab != BottomTab::Editor {
        crate::bottom::select(s, BottomTab::Editor);
    } else if s.page != Page::Arrange {
        s.switch(Page::Arrange);
    }
    crate::workspace::open(s);
}

pub(super) fn show(s: &mut Studio, tx: &mut Tx, page: Page) {
    s.switch(page);
    if matches!(page, Page::Notes | Page::Drums) && !s.automation.active() {
        focus_instrument(s, tx, page);
    }
}

fn focus_instrument(s: &Studio, tx: &mut Tx, page: Page) {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) {
        use crate::workspace::Panel;
        let panel = if page == Page::Drums {
            Panel::Drums
        } else {
            Panel::Notes
        };
        return focus_tab(s, tx, panel);
    }
    // A standalone Notes page can host the native score instead. Only ask
    // for controls in this commit; a missing grid must not steal focus later.
    if s.page != page {
        return;
    }
    #[cfg(feature = "manifold-experimental")]
    let track = s.song.doc().tracks().get(s.track);
    let grid = match page {
        Page::Drums => "drum-steps",
        #[cfg(feature = "manifold-experimental")]
        Page::Notes if track.is_some_and(|t| crate::typing::native_candidate(t)) => "part-score",
        _ => "notes-grid",
    };
    tx.focus(grid, tx.focus_visible());
}

// Selecting a new track invalidates the source of a pending print. Keep the
// guard at execution time so a menu opened before a print can't bypass it.
fn print_blocks_add(s: &mut Studio) -> bool {
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    if crate::grain_panel::print_pending(s) {
        s.notice = "Wait for the Grains print and import before adding a track".into();
        return true;
    }
    #[cfg(feature = "manifold-experimental")]
    if crate::native_part::print_pending(s) {
        s.notice = "Wait for the Strings print before adding a track".into();
        return true;
    }
    let _ = s;
    false
}

/// Use the Mixer's real bus transaction. A return has no send until one is
/// assigned, and must not be synthesized by renaming an ordinary audio lane.
pub(super) fn add_return(s: &mut Studio, _tx: &mut Tx) {
    if print_blocks_add(s) || !tracks::can_create(s) {
        return;
    }
    let mut added = None;
    s.run(|ctl| {
        added = Some(ctl.add_return(rizzdaw_rune::mixer::ReturnKind::Empty)?);
        Ok(())
    });
    if let Some(index) =
        added.and_then(|id| s.song.doc().tracks().iter().position(|t| t.id() == id))
    {
        super::forge::track_added(s);
        s.select_track(index);
        s.reveal_track();
        s.notice = "Empty Return added · assign a send in Mixer".into();
    }
}

pub(super) fn add_track(s: &mut Studio, tx: &mut Tx, kind: Create) {
    if print_blocks_add(s) {
        return;
    }
    let count = s.song.doc().tracks().len();
    tracks::create(s, kind);
    // A draft or automation guard may have refused creation. In particular
    // the requested tab may already be visible beside the pending draft.
    if s.song.doc().tracks().len() <= count {
        return;
    }
    match kind {
        Create::Audio => {}
        Create::Drums => focus_instrument(s, tx, Page::Drums),
        Create::Forge => focus_instrument(s, tx, Page::Notes),
        #[cfg(feature = "manifold-experimental")]
        Create::Strings => {
            #[cfg(feature = "workspace-experimental")]
            if crate::workspace::active(s) {
                return focus_tab(s, tx, crate::workspace::Panel::Strings);
            }
            focus_instrument(s, tx, Page::Notes);
        }
    }
}

fn execute(s: &mut Studio, tx: &mut Tx, id: usize) {
    if !s.commands.is_open() || s.prompt.is_some() {
        return;
    }
    s.commands.close();
    tx.instant();
    match COMMANDS[id].2 {
        Show(page) | Navigate(page, _) => show(s, tx, page),
        Add(kind) => {
            // Keep the existing audio-track landing page outside Arrange.
            // Instruments choose their own editor only after a successful add.
            let edit = kind == Create::Audio && !matches!(s.page, Page::Arrange | Page::Edit);
            add_track(s, tx, kind);
            if edit && s.notice.is_empty() {
                s.switch(Page::Edit);
            }
        }
        Edit(action) => {
            if !matches!(s.page, Page::Arrange | Page::Edit) || action == "step" {
                s.switch(Page::Edit);
            }
            s.apply_action(action);
        }
        Run(f) => f(s, tx),
    }
}

fn add_pattern(s: &mut Studio, bars: i64) {
    if !super::forge::can_add_track(s) {
        return;
    }
    let Some(track) = s.song.doc().tracks().get(s.track).map(|track| track.id()) else {
        s.notice = "Choose a track for the new MIDI phrase".into();
        return;
    };
    let mut created = None;
    s.run(|ctl| {
        created = Some(ctl.append_midi_bars(track, bars)?);
        Ok(())
    });
    if let Some(id) = created
        && let Some(index) = s
            .song
            .doc()
            .track(track)
            .and_then(|track| track.clips().iter().position(|clip| clip.id() == id))
    {
        s.select_clip(s.track, index);
        s.switch(Page::Notes);
        s.notice = format!("Created {bars}-bar MIDI phrase");
    }
}

const ROWS: usize = 10;

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let state = &s.commands;
    let results = state.results();
    let mut field = text_input(&state.query, TextStyle::new(16. * u, 500.))
        .key("command-search")
        .role("combobox")
        .label("Search commands and shortcuts")
        .single_line()
        .auto_complete(AutoComplete::List)
        .has_popup(HasPopup::Listbox)
        .expanded(!results.is_empty())
        .autofocus()
        .max_len(100)
        .size(528. * u, 42. * u)
        .padding(10. * u)
        .fill(p.bg)
        .border(1., p.accent)
        .radius(5. * u)
        .color(p.accent)
        .caret_color(p.accent)
        .placeholder("Search by command or shortcut…", p.dim)
        .on_edit(|s: &mut Studio| &mut s.commands.query)
        .on_input_change(|s: &mut Studio, tx| {
            s.commands.selected = 0;
            s.commands.wheel = 0.;
            tx.instant();
        })
        .on_input_key(|s: &mut Studio, event, tx| {
            let delta = match event.key {
                Key::Up => -1,
                Key::Down => 1,
                Key::PageUp => -(ROWS as isize),
                Key::PageDown => ROWS as isize,
                _ => return false,
            };
            s.commands.step(delta);
            tx.instant();
            true
        })
        .on_submit(|s: &mut Studio, tx| {
            if let Some(&id) = s.commands.results().get(s.commands.selected) {
                execute(s, tx, id);
            }
        });
    // The text input keeps the caret. Identify the exact mounted option that
    // Enter will run, including after filtering or paging the results.
    if let Some(id) = results.get(state.selected) {
        field = field
            .controls("command-results")
            .active_descendant(format!("command-{id}"));
    }

    let mut dialog = el()
        .key("command-palette")
        .role("dialog")
        .label("Commands and shortcuts")
        .modal(true, |s: &mut Studio| s.commands.close())
        .size(560. * u, 484. * u)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .on_wheel(move |s: &mut Studio, ev, tx| {
            if !ev.cancelled {
                s.commands.wheel -= ev.ticks.unwrap_or(ev.dy / (34. * u));
                let steps = s.commands.wheel.trunc() as isize;
                s.commands.wheel -= steps as f32;
                s.commands.step(steps);
                tx.instant();
            }
            true
        })
        .child(
            p.label("Commands & shortcuts", 17., 700., p.accent)
                .absolute(16. * u, 14. * u),
        )
        .child(
            p.label(shortcut("Ctrl+K"), 13., 600., p.dim)
                .absolute(485. * u, 17. * u),
        )
        .child(field.absolute(16. * u, 46. * u));

    let first = state
        .selected
        .saturating_sub(ROWS / 2)
        .min(results.len().saturating_sub(ROWS));
    let mut list = el()
        .key("command-results")
        .role("listbox")
        .label("Matching commands")
        .size(528. * u, 34. * results.len().min(ROWS) as f32 * u);
    for (row, &id) in results.iter().skip(first).take(ROWS).enumerate() {
        let (name, keys, action) = COMMANDS[id];
        let name = match action {
            Edit("loop") if s.song.doc().loop_enabled() => "Toggle loop (currently on)",
            Edit("loop") => "Toggle loop (currently off)",
            _ => playback_name(name, s.playing),
        };
        let keys = localize(state.profile.hint(action, keys));
        let selected = first + row == state.selected;
        let ink = if selected { p.bg } else { p.dim };
        let item = el()
            .key(format!("command-{id}"))
            .role("option")
            .label(if keys.is_empty() {
                name.to_owned()
            } else {
                format!("{name} {keys}")
            })
            .a11y_selected(selected)
            .position_in_set(first + row + 1, results.len())
            .focusable(false)
            .size(528. * u, 32. * u)
            .radius(4. * u)
            .fill(if selected { p.accent } else { p.panel })
            .hover_fill(if selected { p.accent } else { p.bg })
            .on_press(move |s: &mut Studio, tx: &mut Tx| execute(s, tx, id))
            .child(p.label(name, 14., 600., ink).absolute(10. * u, 6. * u))
            .child(p.label(keys, 12., 550., ink).absolute(358. * u, 8. * u));
        list = list.child(item.absolute(0., 34. * row as f32 * u));
    }
    if results.is_empty() {
        dialog = dialog.child(
            p.label("No matching commands", 14., 500., p.dim)
                .absolute(26. * u, 112. * u),
        );
    } else {
        dialog = dialog.child(list.absolute(16. * u, 98. * u));
    }
    let hint = format!(
        "{} / {}     ↑ ↓  Select     Enter  Run     Esc  Close",
        (state.selected + 1).min(results.len()),
        results.len()
    );
    dialog = dialog.child(p.label(hint, 12., 550., p.dim).absolute(18. * u, 451. * u));
    el().absolute(0., 0.)
        .size(w, h)
        .center()
        .fill(p.bg.alpha(0.72))
        .child(dialog)
}

#[cfg(all(test, feature = "workspace-experimental"))]
#[path = "commands/create_in_place.rs"]
mod create_in_place;

#[cfg(test)]
mod rehearse_tests {
    use super::*;
    use rizz_core::Ticks;
    use rune::{Env, Runtime};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    struct Folder(std::path::PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn session() -> anyhow::Result<(Folder, Runtime<Studio>)> {
        let dir = Folder(std::env::temp_dir().join(format!("loop-{}", rizz_core::ClipId::new())));
        std::fs::create_dir(&dir.0)?;
        let path = crate::Controller::create(&dir.0.join("Rehearse.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        let first = score.doc().tracks()[0].id();
        let second = score.ctl.add_track("Bass")?;
        let a = score.ctl.append_midi(first)?;
        let b = score.ctl.append_midi(second)?;
        score.ctl.move_clip(b, 118)?; // ends at 3958; the displayed timeline ends at 7680
        score.reindex();
        let mut s = Studio::new(score);
        s.edit.group.extend([a, b]);
        Ok((
            dir,
            Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.)),
        ))
    }

    fn command(rt: &mut Runtime<Studio>, query: &str) {
        rt.update(|s, tx| {
            open(s);
            s.commands.query.text = query.into();
            let ids = s.commands.results();
            assert_eq!(ids.len(), 1, "{query}");
            execute(s, tx, ids[0]);
            assert!(!s.commands.is_open());
        });
    }

    #[test]
    fn multi_bar_phrase_survives_reopen_and_remains_editable() -> anyhow::Result<()> {
        let (_dir, mut rt) = session()?;
        rt.state.track = 0;
        command(&mut rt, "add 4-bar midi");
        let track = rt.state.song.doc().tracks()[0].id();
        let phrase = rt
            .state
            .song
            .doc()
            .track(track)
            .unwrap()
            .clips()
            .last()
            .unwrap()
            .clone();
        let id = phrase.id();
        assert_eq!(crate::Controller::midi_grid(&phrase)?.bars, 4);
        let ctl = &mut rt.state.song.ctl;
        let fresh =
            |c: &crate::Controller| c.project().track(track).unwrap().clip(id).unwrap().clone();
        ctl.add_note(&phrase, 3791, 52, 83)?;
        ctl.add_note(&fresh(ctl), 4097, 76, 111)?;
        ctl.quantize_notes(&fresh(ctl), &[0, 1], 50)?;
        let mut reopened = crate::Controller::open(ctl.save_copy()?, true)?;
        let before = fresh(&reopened);
        let notes = crate::Controller::midi_grid(&before)?.notes;
        assert_eq!((notes[0].start, notes[1].start), (3816, 4088));
        assert_eq!((notes[0].velocity, notes[1].velocity), (83, 111));
        assert_eq!((notes[0].duration, notes[1].duration), (240, 240));
        reopened.transform_notes(
            &before,
            &[0, 1],
            rizzdaw_rune::controller::MidiTransform {
                semitones: 2,
                ..Default::default()
            },
        )?;
        assert_eq!(
            crate::Controller::midi_grid(&fresh(&reopened))?.notes[1].key,
            78
        );
        assert!(reopened.undo()?);
        assert!(Arc::ptr_eq(&before, &fresh(&reopened)));
        Ok(())
    }

    #[test]
    fn exact_off_grid_moves_preserve_content_and_undo_one_at_a_time() -> anyhow::Result<()> {
        let (_dir, mut rt) = session()?;
        rt.state.song.ctl.set_loop(Some((0, 1979)), true)?;
        let before = rt.state.song.doc().clone();
        let group = rt.state.edit.group.clone();
        command(&mut rt, "loop forward");
        let moved = rt.state.song.doc().clone();
        assert_eq!(moved.loop_range(), Some((Ticks(1979), Ticks(3958))));
        assert!(moved.loop_enabled());
        assert_eq!(moved.tracks(), before.tracks());
        assert_eq!(rt.state.edit.group, group);
        command(&mut rt, "loop back");
        assert_eq!(rt.state.song.doc(), &before);
        command(&mut rt, "undo");
        assert!(Arc::ptr_eq(rt.state.song.doc(), &moved));
        command(&mut rt, "undo");
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }

    #[test]
    fn rejected_commands_leave_history_and_transport_alone() -> anyhow::Result<()> {
        let (_dir, mut rt) = session()?;
        for (range, enabled, query, notice) in [
            (None, false, "loop start", "No loop range"),
            (None, false, "loop forward", "No loop range"),
            (Some((200, 300)), false, "loop back", "Enable"),
            (Some((3959, 4200)), true, "loop start", "beyond"),
            (Some((1978, 3957)), true, "loop back", "fit"), // would start at -1
            (Some((1, 1980)), true, "loop forward", "fit"), // would end at 3959
        ] {
            rt.state.song.ctl.set_loop(range, enabled)?;
            let before = rt.state.song.doc().clone();
            let revision = rt.state.song.ctl.document_revision();
            let transport = (rt.state.position, rt.state.playing);
            rt.state.pending = 0;
            rt.state.notice.clear();
            command(&mut rt, query);
            assert!(rt.state.notice.contains(notice), "{}", rt.state.notice);
            assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
            assert_eq!((rt.state.position, rt.state.playing), transport);
            assert_eq!(rt.state.pending, 0, "unexpected transport or edit request");
        }
        Ok(())
    }

    #[test]
    fn jump_seeks_a_stored_loop_without_enabling_or_playing() -> anyhow::Result<()> {
        let (_dir, mut rt) = session()?;
        rt.state.song.ctl.set_loop(Some((719, 1823)), false)?;
        let before = rt.state.song.doc().clone();
        command(&mut rt, "loop start");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let frame = rt.state.song.ctl.telemetry();
            assert!(!frame.status.playing);
            if frame.position_ticks == 719 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "seek failed: {}",
                rt.state.notice
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, KeyEvent, Runtime};

    #[test]
    fn tools_bank_and_palette_share_the_session() -> anyhow::Result<()> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut rt = Runtime::new(
            Studio::new(crate::Score::load(&path, true)?),
            crate::view,
            (1100., 620.),
            Env::new(true, 1.),
        );
        let original = rt.state.song.doc().clone();
        rt.frame(0.);
        // The tool pages moved from the tools bank into the View menu.
        for (key, page) in [
            ("automation", Page::Automation),
            ("stretch", Page::Stretch),
            ("comp", Page::Comp),
            ("menu-bounce-page", Page::Bounce),
            ("plugins", Page::Plugins),
            ("tracks", Page::Tracks),
            ("record", Page::Record),
            ("menu-relink-page", Page::Relink),
            ("settings", Page::Settings),
            ("ideas", Page::Ideas),
        ] {
            rt.click("menu-view");
            rt.click(key);
            rt.frame(0.016);
            assert!(rt.state.page == page, "{key}");
        }
        rt.click("ideas-chip-0");
        rt.frame(0.016);
        rt.click("ideas-choice-2");
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&original, rt.state.song.doc()));
        rt.click("ideas-apply");
        rt.frame(0.016);
        assert!(
            rt.state.song.ctl.undo_stack().is_dirty(),
            "{}",
            rt.state.notice
        );
        rt.click("menu-view");
        rt.click("arrange");
        rt.frame(0.016);
        rt.click("Undo");
        rt.frame(0.016);
        assert!(rt.state.page == Page::Arrange);
        assert_eq!(rt.state.song.doc(), &original);
        Ok(())
    }

    #[test]
    fn text_focus_keeps_window_shortcuts_out_of_browser_and_palette() -> anyhow::Result<()> {
        fn type_text(rt: &mut Runtime<Studio>, text: &str) {
            for c in text.chars() {
                let event = KeyEvent::from(Key::Text(c.to_string()));
                rt.key(event.clone());
                rt.key_up(event);
                rt.frame(0.016);
            }
        }

        fn finish_query(rt: &mut Runtime<Studio>, field: fn(&Studio) -> &TextEdit) {
            assert_eq!(field(&rt.state).text, "lead");
            // Outside composition Rune's IME area follows the painted caret.
            // Check its advance while the space is still the last character.
            let before = rt.ime_area.expect("focused search caret")[0];
            type_text(rt, " ");
            let edit = field(&rt.state);
            assert_eq!(edit.text, "lead ");
            assert_eq!(edit.range(), (5, 5));
            let after = rt.ime_area.expect("search caret after Space")[0];
            assert!(
                after > before,
                "Space must advance the caret: {before} -> {after}"
            );
            type_text(rt, "one");
            assert_eq!(field(&rt.state).text, "lead one");
        }

        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.layout.browser_open = true;
        s.layout.float_browser = false;
        let mut rt = rune::AppSpec {
            on_key: Some(crate::studio_key),
            ..rune::AppSpec::without_init("Studio", (1920., 1080.), crate::view)
        }
        .with_state(s)
        .on_key_capture(crate::studio_key_capture)
        .modifier_keys()
        .headless_runtime((1920., 1080.), Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        rt.click("browser-search");
        let initial_loop = rt.state.song.doc().loop_enabled();
        let selected = rt.state.edit.group.clone();
        // Probe both entry points directly: Runtime::key alone may let Rune's
        // field consume the event before it reaches the window fallback.
        let check = |rt: &mut Runtime<Studio>| {
            rt.update(|s, tx| {
                assert!(tx.text_focused());
                for key in [
                    Key::Text("l".into()),
                    Key::Command('a'),
                    Key::Text(" ".into()),
                    Key::Delete,
                ] {
                    let event = KeyEvent::from(key);
                    assert!(!crate::studio_key_capture(s, &event, tx));
                    assert!(!crate::studio_key(s, &event, tx));
                }
            });
        };
        check(&mut rt);
        for c in "loop".chars() {
            let ev = KeyEvent::from(Key::Text(c.to_string()));
            rt.key(ev.clone());
            rt.key_up(ev);
        }
        let select_all = KeyEvent {
            key: Key::Command('a'),
            mods: rune::Mods {
                ctrl: true,
                cmd: true,
                ..Default::default()
            },
        };
        rt.key(select_all.clone());
        rt.key_up(select_all);
        for c in "lead".chars() {
            let ev = KeyEvent::from(Key::Text(c.to_string()));
            rt.key(ev.clone());
            rt.key_up(ev);
        }
        rt.frame(0.016);
        finish_query(&mut rt, crate::browser::search_edit);
        rt.update(|_, tx| tx.focus("arrangement", true));
        rt.frame(0.016);
        let open_palette = KeyEvent::from(Key::Command('k'));
        rt.key(open_palette.clone());
        rt.key_up(open_palette);
        type_text(&mut rt, "lead");
        finish_query(&mut rt, |s| &s.commands.query);
        check(&mut rt);
        assert_eq!(rt.state.song.doc().loop_enabled(), initial_loop);
        assert_eq!(rt.state.edit.group, selected);
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("arrangement", true));
        rt.frame(0.016);
        rt.update(|s, tx| {
            assert!(!tx.text_focused());
            assert!(crate::studio_key(s, &KeyEvent::from(Key::Command('a')), tx));
        });
        assert!(!rt.state.edit.group.is_empty());
        Ok(())
    }

    #[test]
    fn search_submits_by_shortcut_and_clicks_filtered_results() -> anyhow::Result<()> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut rt = Runtime::new(
            Studio::new(crate::Score::load(&path, true)?),
            crate::view,
            (1280., 720.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let key = |rt: &mut Runtime<Studio>, k: Key| {
            let event = KeyEvent::from(k);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        rt.update(|s, _| open(s));
        rt.frame(0.016);
        key(&mut rt, Key::Text("ctrl+2".into()));
        key(&mut rt, Key::Enter);
        assert!(rt.state.page == Page::Mixer && !rt.state.commands.is_open());

        #[cfg(target_os = "macos")]
        {
            rt.update(|s, _| open(s));
            rt.frame(0.016);
            key(&mut rt, Key::Text("Cmd+1".into()));
            key(&mut rt, Key::Enter);
            assert!(rt.state.page == Page::Arrange && !rt.state.commands.is_open());
            rt.update(|s, tx| {
                assert!(crate::studio_key(s, &KeyEvent::from(Key::Command(',')), tx));
                assert!(s.page == Page::Settings);
            });
        }

        rt.update(|s, _| open(s));
        rt.frame(0.016);
        key(&mut rt, Key::Text("audio track".into()));
        let count = rt.state.song.doc().tracks().len();
        let id = rt.state.commands.results()[0];
        rt.click(&format!("command-{id}"));
        assert_eq!(rt.state.song.doc().tracks().len(), count + 1);
        assert!(!rt.state.commands.is_open());
        Ok(())
    }
}
