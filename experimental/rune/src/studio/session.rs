use super::{Controller, Palette, Score, Studio, Style};
use rizzdaw_rune::design::{Accent, Direction, tooltip, tooltip_keys};
use rune::{CloseResponse, El, FileDialogOptions, QuitResponse, Tx, el};
use std::path::{Path, PathBuf};

const WAIT_FOR_SAVE: &str = "Save in progress · retry your request after saving finishes";

#[cfg(test)]
pub(crate) fn settle_save(rt: &mut rune::Runtime<Studio>) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.state.saving.is_some() {
        assert!(Instant::now() < deadline, "save worker timed out");
        rt.update(|s, _| {
            s.poll_save();
        });
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[path = "session/path_entry.rs"]
mod path_entry;
#[cfg(test)]
#[path = "session/r10_modal.rs"]
mod r10_modal;
#[cfg(test)]
#[path = "session/recovery_flow.rs"]
mod recovery_flow;
#[cfg(all(test, feature = "manifold-experimental"))]
#[path = "session/strings_pending_tests.rs"]
mod strings_pending_tests;
pub(crate) use path_entry::{PathState, find_recovery, path_button, project_overlay};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Arrange,
    Mixer,
    Devices,
    Edit,
    Notes,
    Drums,
    Browser,
    Routing,
    Sampler,
    Output,
    Automation,
    Bounce,
    Comp,
    Stretch,
    Relink,
    Record,
    Plugins,
    Tracks,
    Settings,
    Ideas,
    TakeCompare,
}
#[derive(Clone, PartialEq, Eq)]
pub enum Transition {
    Open(PathBuf),
    Reviewed(PathBuf, blake3::Hash),
    Relocate { missing: PathBuf, chosen: PathBuf },
    New(PathBuf, Option<&'static str>),
    Close,
    Quit,
}

pub fn style_for_direction(direction: Direction) -> Style {
    match direction {
        Direction::Precision => Style::Precision,
        Direction::Instrument => Style::Instrument,
        Direction::Technical => Style::Minimal,
    }
}

pub fn direction_for_style(style: Style) -> Direction {
    match style {
        Style::Precision => Direction::Precision,
        Style::Instrument => Direction::Instrument,
        Style::Minimal => Direction::Technical,
    }
}

impl Studio {
    pub fn direction(&self) -> Direction {
        direction_for_style(self.style)
    }

    /// Apply a visual direction and remember it as an app preference. Style
    /// is user chrome, not project data, so it lives in layout.json and must
    /// survive opening or creating a project.
    pub fn set_style(&mut self, style: Style) {
        if self.style == style {
            return;
        }
        self.style = style;
        self.layout.theme = direction_for_style(style);
        self.layout.mark();
    }

    /// Apply an accent override process-wide and remember it. Floating shared
    /// windows construct their own palettes, but every palette reads the same
    /// token override on its next frame.
    pub fn set_accent(&mut self, accent: Option<Accent>) {
        if self.layout.accent == accent {
            return;
        }
        self.layout.accent = accent;
        rizzdaw_rune::design::set_accent_override(accent);
        self.layout.mark();
    }

    fn saved_project_notice(&self) -> &'static str {
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        if self.grain_preview_only() {
            return "Project saved · Grain preview is temporary · Print WAV, then save to keep the take";
        }
        "Saved project"
    }

    pub fn save_current(&mut self, tx: &mut Tx) {
        if self.project_path.active() || self.prompt.is_some() {
            return;
        }
        self.project_path.invalidate();
        if let Some(flight) = &mut self.saving {
            flight.queue(&mut self.song.ctl);
        } else if self.target.is_none() {
            save_dialog(self, tx, false);
        } else {
            use rizzdaw_rune::controller::save::SaveFlight;
            match SaveFlight::start(&mut self.target, &mut self.song.ctl) {
                Ok(flight) => {
                    self.notice.clear();
                    self.saving = Some(flight);
                }
                Err(e) => self.notice = format!("Save failed: {e:#} · use Save As"),
            }
        }
    }

    pub(super) fn poll_save(&mut self) -> bool {
        let Some(result) = self
            .saving
            .as_mut()
            .and_then(|job| job.poll(&mut self.song.ctl))
        else {
            return false;
        };
        self.saving = None;
        match result {
            Ok(target) => {
                self.target = Some(target);
                if self.notice == WAIT_FOR_SAVE {
                    self.notice = "Snapshot saved · retry your request".into();
                } else if self.notice.is_empty() {
                    self.notice = if self.dirty() {
                        "Snapshot saved · newer changes unsaved"
                    } else {
                        self.saved_project_notice()
                    }
                    .into();
                }
            }
            Err(e) => self.notice = format!("Save failed: {e:#} · use Save As"),
        }
        true
    }

    fn wait_for_save(&mut self) -> bool {
        if self.saving.is_none() {
            return false;
        }
        self.notice = WAIT_FOR_SAVE.into();
        true
    }

    fn save_in_place(&mut self) -> bool {
        let Some(target) = &mut self.target else {
            return false;
        };
        match target.save(&mut self.song.ctl) {
            Ok(()) => {
                self.notice = self.saved_project_notice().into();
                true
            }
            Err(e) => {
                self.notice = format!("Save failed: {e:#} · use Save as");
                false
            }
        }
    }
    pub fn freeze_track(&mut self) {
        if let Some(id) = self.song.doc().tracks().get(self.track).map(|t| t.id()) {
            self.run(|c| c.freeze_track(id));
        }
    }
    pub fn thaw_track(&mut self) {
        if let Some(id) = self.song.doc().tracks().get(self.track).map(|t| t.id()) {
            self.run(|c| c.thaw_track(id));
        }
    }
    pub fn import(&mut self, path: &std::path::Path) {
        let Some(track) = self.song.doc().tracks().get(self.track).map(|t| t.id()) else {
            self.notice = "Add a track before import".into();
            return;
        };
        let tick = self.position;
        let mut placed = None;
        self.run(|ctl| {
            placed = Some(ctl.import_audio(path, track, tick)?);
            Ok(())
        });
        if let Some(id) = placed
            && let Some(index) = self.song.doc().tracks()[self.track]
                .clips()
                .iter()
                .position(|c| c.id() == id)
        {
            self.select_clip(self.track, index);
            self.switch(Page::Arrange);
            self.notice = format!(
                "Imported {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
        }
    }
    pub fn switch(&mut self, page: Page) {
        if self.automation.active() && page != Page::Automation {
            self.notice = "Finish or discard the automation pass first".into();
            return;
        }
        #[cfg(feature = "workspace-experimental")]
        if crate::workspace::route_editor(self, page) {
            return;
        }
        if self.page != page {
            crate::timeline_tools::close(self);
            if self.page == Page::Plugins {
                self.plugins.interrupt();
            }
            #[cfg(feature = "workspace-experimental")]
            crate::workspace::interrupt(self);
            if self.page == Page::Browser {
                super::browser::import::dismiss(self);
            }
            crate::typing::cancel(self);
            super::mix::discard_exact_entries(self);
            self.edit.clear_file_drop();
            self.edit.rename_entry = None;
            self.edit.fade_entry = None;
            self.automation.cancel_range();
            if self.page == Page::TakeCompare {
                super::takes::stop(self);
            }
        }
        self.page = page;
        self.pending = self.pending.max(1);
        if page == Page::Arrange || page == Page::Edit {
            self.first = self
                .first
                .min(self.track)
                .max((self.track + 1).saturating_sub(self.visible_rows.get()));
        }
    }
    fn dirty(&self) -> bool {
        self.song.ctl.undo_stack().is_dirty() || self.song.ctl.plugin_changes_pending()
    }

    fn needs_grain_decision(&self) -> bool {
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        return self.grain_preview_edited();
        #[cfg(not(all(feature = "workspace-experimental", feature = "manifold-experimental")))]
        false
    }

    pub(super) fn undo(&mut self) {
        self.history(true);
    }

    pub(super) fn redo(&mut self) {
        self.history(false);
    }

    fn history(&mut self, undo: bool) {
        // A pending take can need Undo to clear an overlapping clip. Allow
        // that step, but never remove its only commit destination.
        let owners = [self.midiin.take_owner(), self.record.take_owner()];
        if owners.iter().any(Option::is_some) {
            let mut history = self.song.ctl.undo_stack().clone();
            let next = if undo { history.undo() } else { history.redo() };
            if self.song.ctl.plugin_changes_pending()
                || next.is_some_and(|doc| {
                    owners
                        .into_iter()
                        .flatten()
                        .any(|id| doc.track(id).is_none())
                })
            {
                self.notice = "Finish the take in Record before changing its track history".into();
                return;
            }
        }
        #[cfg(feature = "manifold-experimental")]
        if crate::native_part::draft_pending(self)
            && !crate::native_part::history_keeps_owner(self, undo)
        {
            crate::native_part::reveal_draft(self);
            self.notice = "Strings: Apply or Cancel the draft before Undo or Redo".into();
            return;
        }
        self.run(|ctl| if undo { ctl.undo() } else { ctl.redo() }.map(drop));
    }

    fn prompt_transition(&mut self, action: Transition) {
        // Don't retarget an outstanding discard decision underneath a held
        // pointer (e.g. a native Quit arriving while New is awaiting review).
        if self.prompt.is_some() && self.needs_grain_decision() {
            return;
        }
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        self.retire_grain_audition();
        self.prompt = Some(action);
    }

    pub fn request(&mut self, action: Transition, tx: &mut Tx) {
        if self.wait_for_save() || self.project_path.active() {
            return;
        }
        self.project_path.invalidate();
        crate::typing::cancel(self);
        if self.take_pending() {
            return;
        }
        if self.output.busy() {
            self.notice = crate::output::WAIT_NOTICE.into();
            return;
        }
        if self.dirty() || self.needs_grain_decision() {
            self.prompt_transition(action);
        } else {
            self.proceed(action, tx)
        }
    }
    // Instrument drafts and prints aren't in history until applied or
    // imported. Don't consume an existing dirty decision or grant permission
    // to close while that edit is still outstanding.
    #[cfg(feature = "manifold-experimental")]
    fn instrument_pending(&mut self) -> bool {
        let message = match &*self {
            #[cfg(feature = "workspace-experimental")]
            s if crate::grain_panel::print_pending(s) => {
                "Wait for the Grains print and import to finish, then retry"
            }
            s if crate::native_part::print_pending(s) => {
                "Wait for the Strings print to finish, then retry"
            }
            s if crate::native_part::draft_pending(s) => {
                crate::native_part::reveal_draft(self);
                "Strings: Apply the draft or choose Cancel to discard it, then retry"
            }
            _ => return false,
        };
        self.allow_close = false;
        self.notice = if self.prompt.is_some() {
            format!("Esc to go back · {message}")
        } else {
            message.into()
        };
        true
    }
    fn forge_pending(&mut self) -> bool {
        if !crate::forge::pending(self) {
            return false;
        }
        self.allow_close = false;
        crate::forge::reveal(self);
        let message = if crate::forge::saving_preset(self) {
            "Wait for the preset save to finish"
        } else if self.song.ctl.forge_edit_active() {
            "Wait for the Forge print to finish"
        } else {
            "Apply or cancel the Forge draft first"
        };
        self.notice = if self.prompt.is_some() {
            format!("Esc to go back · {message}")
        } else {
            message.into()
        };
        true
    }

    fn take_pending(&mut self) -> bool {
        if self.performance_take.active() {
            self.allow_close = false;
            self.notice = "Stop and keep or cancel the instrument take in Arrange first".into();
            return true;
        }
        // Both request and proceed (including confirmed Discard) check here,
        // as do native close/quit callbacks before honoring allow_close.
        #[cfg(feature = "manifold-experimental")]
        if self.instrument_pending() {
            return true;
        }
        if self.forge_pending() {
            return true;
        }
        if self.song.ctl.plugin_editor_open() {
            self.notice = "Close native plugin editors first".into();
            return true;
        }
        if self.automation.active() {
            self.notice = "Finish or discard the automation pass first".into();
            return true;
        }
        if self.midiin.active() {
            self.switch(Page::Record);
            self.notice = "Stop or discard the MIDI take first".into();
            return true;
        }
        if !self.record.active() {
            return false;
        }
        self.switch(Page::Record);
        self.notice = "Commit or cancel the current take first".into();
        true
    }
    fn proceed(&mut self, action: Transition, tx: &mut Tx) {
        if self.wait_for_save() || self.take_pending() {
            return;
        }
        let mut reviewed = None;
        let (path, relocating, template) = match action {
            Transition::Open(path) => (path, None, None),
            Transition::Reviewed(path, generation) => {
                reviewed = Some(generation);
                (path, None, None)
            }
            Transition::Relocate { missing, chosen } => (chosen, Some(missing), None),
            Transition::New(path, template) => match Controller::create_reviewed(&path) {
                Ok((path, generation)) => {
                    // An intervening replacement must never inherit New's template.
                    reviewed = Some(generation);
                    (path, None, template)
                }
                Err(e) => {
                    self.notice = format!("New: {e:#}");
                    return;
                }
            },
            Transition::Close | Transition::Quit => {
                // Approved Tx exits bypass the native request hooks. The last
                // preference change may still be inside the layout debounce.
                self.layout.flush(&self.paths.local);
                self.allow_close = true;
                if matches!(action, Transition::Close) {
                    tx.close_window();
                } else {
                    tx.quit();
                }
                return;
            }
        };
        match Score::load_generation(&path, self.null, reviewed) {
            Ok(song) => {
                let style = self.style;
                let accent = self.layout.accent;
                let (reduced, hide) = (self.settings.reduced, self.settings.hide_overview);
                // App-level preferences live in memory and flush debounced; a
                // session reset reloads layout.json from disk, so carry the
                // live copies across or recent-project memory and startup
                // choices would silently revert to the last flush.
                let recents = std::mem::take(&mut self.layout.recents);
                let (tour_done, startup, default_template) = (
                    self.layout.tour_done,
                    self.layout.startup,
                    self.layout.default_template.clone(),
                );
                // The remembered output and the deliberate-silence flag are
                // live memory too: the debounced layout flush may lag a
                // fresh Apply by seconds, and a rebuild that re-read the
                // stale disk copy would reopen the previous device — or
                // worse, break the explicit silence the musician asked for
                // with a transient hardware open.
                let audio_memory = (
                    self.layout.audio_device_id.clone(),
                    self.layout.audio_device_name.clone(),
                    self.layout.audio_sample_rate,
                    self.layout.audio_buffer_size,
                );
                let null_explicit = self.null_explicit;
                let ui_zoom = self.ui_zoom;
                #[cfg(feature = "workspace-experimental")]
                let live_layout = {
                    crate::workspace::interrupt(self);
                    (
                        std::mem::take(&mut self.layout),
                        std::mem::take(&mut self.workspace),
                        std::mem::take(&mut self.float_handles),
                        std::mem::take(&mut self.float_group),
                    )
                };
                *self = Studio::new(song);
                #[cfg(feature = "workspace-experimental")]
                {
                    (
                        self.layout,
                        self.workspace,
                        self.float_handles,
                        self.float_group,
                    ) = live_layout;
                    self.workspace.grains_loaded = false;
                    crate::float::project_replaced(self, tx);
                }
                self.ui_zoom = ui_zoom;
                self.layout.ui_zoom = Some(ui_zoom);
                self.layout.recents = recents;
                self.layout.tour_done = tour_done;
                self.layout.startup = startup;
                self.layout.default_template = default_template;
                self.layout.audio_device_id = audio_memory.0;
                self.layout.audio_device_name = audio_memory.1;
                self.layout.audio_sample_rate = audio_memory.2;
                self.layout.audio_buffer_size = audio_memory.3;
                self.null_explicit = null_explicit;
                // The constructor seeded the settings panel from the stale
                // disk copy; reseed from the live memory just restored, then
                // reapply the remembered output against it. With deliberate
                // silence active the reapply is a no-op — no transient
                // hardware open — because the silent driver was a choice.
                self.settings.seed_request(&self.layout);
                crate::reapply_remembered_output(self);
                self.pending_template = template.and_then(crate::templates::by_id);
                self.settings.reduced = reduced;
                self.settings.hide_overview = hide;
                // The constructor adopts the verified save target at every
                // entry point; nothing further is needed here.
                // Theme/accent are application preferences, not part of the
                // project being opened; keep the user's current choices across
                // the session reset even if layout.json has not flushed yet.
                self.set_style(style);
                self.set_accent(accent);
                // Chosen projects enter recent-project memory; the demo boot
                // never passes through here, and recovery artifacts are
                // filtered by the store itself.
                if let Some(stale) = relocating {
                    self.layout.recents.relocate(&stale, &path);
                } else {
                    self.layout.recents.record(&path);
                }
                self.layout.mark();
                // Recovery discovery on next launch starts from these paths.
                // Don't leave a newly opened project behind the layout debounce.
                self.layout.flush(&self.paths.local);
                crate::apply_pending_template(self);
                tx.focus("arrangement", false);
                tx.instant();
            }
            Err(e) => {
                if !super::relink::offer_generation(self, &path, reviewed) {
                    self.notice = format!("Open: {e:#}")
                }
            }
        }
    }
}

pub fn close_request(s: &mut Studio, _: &mut Tx) -> CloseResponse {
    if s.wait_for_save() || s.project_path.active() {
        return CloseResponse::Defer;
    }
    s.project_path.invalidate();
    crate::typing::cancel(s);
    if s.take_pending() || s.output.busy() {
        return CloseResponse::Defer;
    }
    if (s.dirty() || s.needs_grain_decision()) && !s.allow_close {
        s.prompt_transition(Transition::Close);
        CloseResponse::Defer
    } else {
        // Teardown is the last chance to persist recents and layout state;
        // the debounced poll save may be inside its throttle window.
        let dir = s.paths.local.clone();
        s.layout.flush(&dir);
        CloseResponse::Close
    }
}
pub fn quit_request(s: &mut Studio, _: &mut Tx) -> QuitResponse {
    if s.wait_for_save() || s.project_path.active() {
        return QuitResponse::Defer;
    }
    s.project_path.invalidate();
    crate::typing::cancel(s);
    if s.take_pending() || s.output.busy() {
        return QuitResponse::Defer;
    }
    if (s.dirty() || s.needs_grain_decision()) && !s.allow_close {
        s.prompt_transition(Transition::Quit);
        QuitResponse::Defer
    } else {
        let dir = s.paths.local.clone();
        s.layout.flush(&dir);
        QuitResponse::Quit
    }
}
pub fn open(s: &mut Studio, tx: &mut Tx) {
    choose_open(s, tx, None);
}

pub fn locate(s: &mut Studio, tx: &mut Tx, missing: PathBuf) {
    choose_open(s, tx, Some(missing));
}

fn choose_open(s: &mut Studio, tx: &mut Tx, missing: Option<PathBuf>) {
    if s.wait_for_save() || s.prompt.is_some() || s.project_path.active() {
        return;
    }
    super::link::before_chooser(s);
    let ticket = path_entry::Ticket::begin(s);
    let opts = FileDialogOptions {
        title: "Open project".into(),
        ..Default::default()
    }
    .filter("RizzDAW project", &["rizz", "json"]);
    tx.open_file(opts, move |s: &mut Studio, answer, tx| match answer {
        _ if !ticket.accept(s) => {}
        Ok(Some(chosen)) => {
            if ticket.current_for(s, &path_entry::Action::Open(None)) {
                open_chosen(s, tx, chosen, missing);
            }
        }
        Ok(None) => {}
        Err(e) => path_entry::fallback(
            s,
            tx,
            ticket,
            path_entry::Action::Open(missing),
            e.to_string(),
        ),
    });
}

fn open_chosen(s: &mut Studio, tx: &mut Tx, chosen: PathBuf, missing: Option<PathBuf>) {
    let action = match missing {
        Some(missing) => Transition::Relocate { missing, chosen },
        None => Transition::Open(chosen),
    };
    s.request(action, tx);
}
pub fn import_dialog(s: &mut Studio, tx: &mut Tx) {
    // A missing Linux portal may look just like an explicit Cancel. Never
    // require a native reply to make the in-app file picker reachable.
    if cfg!(target_os = "linux") {
        super::browser::import::open(s, tx);
    } else {
        super::browser::import::native(s, tx);
    }
}
/// Where a file dialog for a project starts. A new project starts in the
/// musician's project home — not in whatever directory the currently open
/// session (often the bundled demo inside the install tree, which is
/// read-only in real deployments) happens to live in. Save-as keeps the
/// session's own directory, matching the sibling-save media constraint.
fn dialog_directory(new: bool, session_parent: Option<&Path>) -> PathBuf {
    if new {
        crate::projects_dir()
    } else {
        session_parent
            .map(PathBuf::from)
            .unwrap_or_else(crate::projects_dir)
    }
}

/// Prepare the project home for a new-project dialog. A first-launch
/// musician has no project home yet, and Rune's Windows file dialog silently
/// falls back to the last-used folder when its SetFolder target does not
/// exist — which is how new projects ended up inside the install tree. The
/// home must therefore exist before the dialog opens, and when it cannot be
/// created the musician must see a visible refusal: never a silent fall back
/// to the last-used folder.
fn prepare_project_home(home: &Path) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|e| {
        format!(
            "New project: cannot create the project home {}: {e} — free the path or fix its permissions, then try again",
            home.display()
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveIntent {
    New,
    SaveAs,
    SaveAndContinue,
}

fn missing_name(name: &str) -> bool {
    let name = name.trim();
    name.is_empty() || name.eq_ignore_ascii_case(".rizz")
}

/// Only the suggestion converts interchange names. A native name can itself
/// end in several `.rizz` suffixes; each one belongs to the musician.
fn suggested_name(source: &Path) -> Option<String> {
    let json = source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let name = if json {
        source.file_stem()?
    } else {
        source.file_name()?
    }
    .to_str()?;
    if missing_name(name) {
        return None;
    }
    match Path::new(name).extension() {
        Some(ext) if !json || ext.eq_ignore_ascii_case("rizz") => Some(name.into()),
        _ => Some(format!("{name}.rizz")),
    }
}

const UNTITLED: &str = "Untitled.rizz";

fn save_options(source: &Path, intent: SaveIntent) -> FileDialogOptions {
    let (title, name) = match intent {
        SaveIntent::New => ("New project", None),
        SaveIntent::SaveAs | SaveIntent::SaveAndContinue => {
            ("Save project as", suggested_name(source))
        }
    };
    FileDialogOptions {
        title: title.into(),
        directory: Some(dialog_directory(intent == SaveIntent::New, source.parent())),
        file_name: Some(name.unwrap_or_else(|| UNTITLED.into())),
        ..Default::default()
    }
    .filter("RizzDAW project", &["rizz"])
}

/// Never rebuild a chooser answer from display text. Only supply an absent
/// extension; the verified publisher decides whether an explicit one is valid.
fn chosen_project_path(mut path: PathBuf) -> Option<PathBuf> {
    let name = path.file_name()?;
    // file_name() skips a trailing separator or `/.`; don't name a sibling
    // after the selected directory when the filename is actually empty.
    if !path
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(name.as_encoded_bytes())
        || name.to_str().is_some_and(missing_name)
    {
        return None;
    }
    if path.extension().is_none() {
        path.set_extension("rizz");
    }
    Some(path)
}

pub fn save_dialog(s: &mut Studio, tx: &mut Tx, new: bool) {
    let intent = if new {
        SaveIntent::New
    } else {
        SaveIntent::SaveAs
    };
    choose_project(s, tx, intent);
}

fn choose_project(s: &mut Studio, tx: &mut Tx, intent: SaveIntent) {
    if s.project_path.active() || s.prompt.is_some() != (intent == SaveIntent::SaveAndContinue) {
        return;
    }
    // A template belongs to this one New request. A failed chooser, cancelled
    // dirty prompt or blocked transition must never apply it to a later Open.
    let template = if intent == SaveIntent::New {
        s.pending_template.take().map(|spec| spec.id)
    } else {
        None
    };
    if s.wait_for_save() {
        return;
    }
    super::link::before_chooser(s);
    let mut options = save_options(s.song.ctl.source(), intent);
    // Keep the leaf until the chooser answers: a failed chooser hands the
    // same request to the manual field, still anchored beside the source.
    if intent != SaveIntent::New
        && let Some(name) = &s.project_path.retry_name
    {
        options.file_name = Some(name.clone());
    }
    if intent == SaveIntent::New
        && let Some(home) = options.directory.as_deref()
        && let Err(msg) = prepare_project_home(home)
    {
        s.notice = msg;
        return;
    }
    let ticket = path_entry::Ticket::begin(s);
    let continuing = intent == SaveIntent::SaveAndContinue;
    tx.save_file(options, move |s: &mut Studio, answer, tx| {
        // A newer Close/Open/Quit request can replace the decision even when
        // the document hasn't changed. Never consume the newer request.
        if !ticket.accept(s) {
            return;
        }
        if intent != SaveIntent::New && answer.is_ok() {
            s.project_path.retry_name = None;
        }
        let action = if intent == SaveIntent::New {
            path_entry::Action::New(template)
        } else {
            path_entry::Action::Save
        };
        let path = match answer {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(e) => {
                // An unavailable picker is not permission to create a file.
                // Keep the selected template only for this naming request.
                path_entry::fallback(s, tx, ticket, action, e.to_string());
                return;
            }
        };
        // A chooser can outlive edits in another window. Undo can restore
        // the same snapshot; Save As can change just the source.
        if !ticket.current_for(s, &action) {
            return;
        }
        let Some(path) = chosen_project_path(path) else {
            s.notice = "Enter a project name before .rizz".into();
            return;
        };
        if intent == SaveIntent::New {
            request_new(s, tx, path, template);
            return;
        }
        if !publish_as(s, tx, &path, continuing) {
            s.project_path.retry_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|name| {
                    !name.chars().any(char::is_control)
                        && !crate::recents::is_internal_path(Path::new(name))
                })
                .map(str::to_owned);
        }
    });
}

/// Refuse known-bad names before asking to discard the current project.
/// Controller::create still publishes exclusively after the dirty decision.
fn request_new(s: &mut Studio, tx: &mut Tx, path: PathBuf, template: Option<&'static str>) {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let reason = if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rizz"))
    {
        "Use a new .rizz filename."
    } else if lower.starts_with("rune backup ")
        || lower.starts_with("rune copy ")
        || lower.starts_with("autosave-")
        || lower.starts_with(".rune-")
        || lower.contains(".rune_")
    {
        "Choose a project name outside the reserved recovery and backup names."
    } else if !path.parent().is_some_and(Path::is_dir) {
        "Choose an existing folder for the new project."
    } else if std::fs::symlink_metadata(&path).is_ok() {
        "That name already exists. Choose a new filename."
    } else {
        s.request(Transition::New(path, template), tx);
        return;
    };
    s.notice = format!("New: {reason}");
}

fn local_destination(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    path.is_absolute()
}

fn same_folder(source: &Path, path: &Path) -> bool {
    let parent = |file: &Path| {
        file.parent()
            .and_then(|dir| rizz_persist::paths::canonical_path(dir).ok())
    };
    let here = parent(source);
    here.is_some() && here == parent(path)
}

/// Preflight only for feedback. Publication still checks the canonical
/// parent and atomically creates a new file, even if a competitor races us.
fn check_destination(source: &Path, path: &Path) -> anyhow::Result<()> {
    use anyhow::ensure;

    ensure!(
        local_destination(path),
        "Enter a full local path beside this project."
    );
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rizz")),
        "Use a new .rizz filename."
    );
    ensure!(
        same_folder(source, path),
        "Save As needs a new file in this project's folder. File → Collect to folder path makes a separate copy with media; it doesn't switch projects."
    );
    ensure!(
        path.file_name() != source.file_name() && std::fs::symlink_metadata(path).is_err(),
        "That name already exists. Choose a new filename; Save As never replaces files."
    );
    Ok(())
}

pub(super) fn publish_as(s: &mut Studio, tx: &mut Tx, path: &Path, continuing: bool) -> bool {
    if s.wait_for_save() {
        return false;
    }
    // A draft can have started in another window while the picker was open.
    #[cfg(feature = "manifold-experimental")]
    if continuing && s.instrument_pending() {
        return false;
    }
    if continuing && s.forge_pending() {
        return false;
    }
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    if let Some(reason) = crate::grain_panel::save_as_blocker(s) {
        s.notice = reason.into();
        return false;
    }
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    let old_path = s.song.ctl.source().to_owned();
    match check_destination(s.song.ctl.source(), path)
        .and_then(|()| s.song.ctl.save_as_verified(path))
    {
        Ok(target) => {
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            crate::grain_panel::rebind_saved_preview(s, &old_path);
            s.project_path.retry_name = None;
            // The menu reads candidate() directly, before the next poll
            // binds recovery to the new source. Retire only the old offer
            // and scan; its checkpoint remains recoverable on disk.
            s.recovery.dismiss();
            s.target = target;
            s.layout.recents.record(path);
            s.layout.mark();
            s.layout.flush(&s.paths.local);
            s.notice = format!("Saved {}", path.display());
            if s.needs_grain_decision() {
                s.notice = format!("{} · {}", s.saved_project_notice(), path.display());
            }
            // Cancel, failure or outstanding changes leave the decision open.
            if continuing
                && !s.dirty()
                && !s.needs_grain_decision()
                && let Some(action) = s.prompt.take()
            {
                s.proceed(action, tx);
            }
            true
        }
        Err(e) => {
            s.notice = if continuing {
                format!("Save failed: {e:#} — your work is still here")
            } else {
                format!("Save: {e:#}")
            };
            false
        }
    }
}

pub fn page(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if let Some(view) = super::fx::detached_page(s, p, w, h) {
        return view;
    }
    #[cfg(feature = "workspace-experimental")]
    if let Some(view) = crate::float::detached_page(s, p, w, h) {
        return view;
    }
    match s.page {
        Page::TakeCompare => super::takes::view(s, p, w, h),
        Page::Ideas => super::ideas::view(s, p, w, h),
        Page::Settings => super::settings::view(s, p, w, h),
        Page::Tracks => super::tracks::view(s, p, w, h),
        Page::Plugins => super::plugins::view(s, p, w, h),
        Page::Record => super::record::view(s, p, w, h).key("record-panel"),
        Page::Automation => super::automation::view(s, p, w, h),
        Page::Stretch => super::stretch::view(s, p, w, h),
        Page::Bounce => super::bounce::view(s, p, w, h),
        Page::Comp => super::comp::view(s, p, w, h).key("comp-panel"),
        Page::Relink => super::relink::view(s, p, w, h),
        Page::Mixer => super::mix::view(s, w, h),
        Page::Browser => super::browser::view(s, p, w, h),
        Page::Routing => super::routing::view(s, p, w, h),
        Page::Sampler => super::sampler::view(s, p, w, h),
        Page::Notes => super::notes::view(s, p, w, h),
        Page::Drums => super::drums::view(s, p, w, h),
        Page::Devices => super::fx::view(s, w, h),
        Page::Output => super::output::view(s, p, w, h),
        Page::Arrange | Page::Edit => p.arrangement(s, w, h),
    }
}

/// The dirty-close dialog's Save choice: save, then continue the pending
/// transition. In-place targets save synchronously and continue; projects
/// without a save target yet — never-saved or interchange format — need the
/// save-then-continue dialog, whose callback expects this pending prompt.
pub(crate) fn save_and_continue(s: &mut Studio, tx: &mut Tx) {
    if s.wait_for_save() || s.prompt.is_none() || s.project_path.active() {
        return;
    }
    #[cfg(feature = "manifold-experimental")]
    if s.instrument_pending() {
        return;
    }
    if s.forge_pending() {
        return;
    }
    if s.target.is_none() {
        choose_project(s, tx, SaveIntent::SaveAndContinue);
    } else if s.save_in_place()
        && !s.dirty()
        && !s.needs_grain_decision()
        && let Some(action) = s.prompt.take()
    {
        // A clean undo stack alone doesn't prove the file still exists or
        // that SaveTarget accepted the current generation.
        s.proceed(action, tx);
    }
}

fn confirmation(s: &Studio, action: &Transition, p: &Palette, w: f32, h: f32) -> El {
    let grain = s.needs_grain_decision();
    if grain && !s.dirty() {
        let expected = action.clone();
        let session = s.session_id;
        let revision = s.song.ctl.document_revision();
        let u = p.scale;
        let prompt = el()
            .key("grain-unsaved")
            .role("dialog")
            .label("Discard unprinted Grain edits? Keep editing to print the take before leaving.")
            .modal(true, |s: &mut Studio| s.prompt = None)
            .size(304. * u, 148. * u)
            .fill(p.panel)
            .radius(8. * u)
            .border(1., p.dim)
            .child(
                p.label("Discard unprinted Grain edits?", 16., 700., p.accent)
                    .absolute(12. * u, 14. * u),
            )
            .child(
                p.label("Save keeps the song, not this preview.", 13., 500., p.ink)
                    .absolute(12. * u, 46. * u),
            )
            .child(
                p.label("Use Print WAV, then save the take.", 13., 500., p.ink)
                    .absolute(12. * u, 68. * u),
            )
            .child(
                p.control("grain-keep-editing", "Keep editing", 126., true, |s| {
                    s.prompt = None
                })
                .autofocus()
                .press_on_return()
                .absolute(12. * u, 105. * u),
            )
            .child(
                p.control(
                    "grain-discard-preview",
                    "Discard preview",
                    144.,
                    false,
                    |_| {},
                )
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    // A later document edit must get its own save decision.
                    if s.session_id == session
                        && s.song.ctl.document_revision() == revision
                        && s.prompt.as_ref() == Some(&expected)
                        && !s.dirty()
                        && s.needs_grain_decision()
                        && let Some(action) = s.prompt.take()
                    {
                        s.proceed(action, tx);
                    }
                })
                .press_on_return()
                .absolute(148. * u, 105. * u),
            );
        return el()
            .absolute(0., 0.)
            .size(w, h)
            .center()
            .fill(p.bg.alpha(0.72))
            .child(prompt);
    }
    let question = match action {
        Transition::Quit => "Save changes before quitting RizzDAW?",
        Transition::Close => "Save changes before closing this window?",
        _ => "Save changes before continuing?",
    };
    let u = p.scale;
    let dialog = el()
        .key("unsaved")
        .role("dialog")
        .label(format!("Unsaved changes. {question}"))
        .modal(true, |s: &mut Studio| s.prompt = None)
        .size(460. * u, 145. * u)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .child(
            p.label(question, 19., 700., p.accent)
                .absolute(22. * u, 18. * u),
        )
        .child(
            p.label(
                if grain {
                    "Don’t save discards song and Grain preview edits."
                } else {
                    "If you choose Don’t save, your changes will be lost."
                },
                13.,
                500.,
                p.dim,
            )
            .absolute(22. * u, 52. * u),
        )
        .child(
            tooltip(
                p.control("save-and-continue", "Save", 96., true, |_| {})
                    .on_press(save_and_continue),
                "Save the project and continue",
            )
            .autofocus()
            .absolute(16. * u, 96. * u),
        )
        .child(path_entry::continue_button(p).absolute(120. * u, 96. * u))
        .child(
            tooltip(
                p.control("discard", "Don't save", 96., false, |_| {})
                    .on_press(|s: &mut Studio, tx: &mut Tx| {
                        #[cfg(feature = "manifold-experimental")]
                        if s.instrument_pending() {
                            return;
                        }
                        if s.forge_pending() {
                            return;
                        }
                        if let Some(action) = s.prompt.take() {
                            s.proceed(action, tx);
                        }
                    }),
                "Continue without saving — changes will be lost",
            )
            .absolute(244. * u, 96. * u),
        )
        .child(
            tooltip_keys(
                p.control("cancel-discard", "Cancel", 96., true, |s| s.prompt = None),
                "Keep editing this project",
                ["Esc"],
            )
            .absolute(348. * u, 96. * u),
        );
    el().absolute(0., 0.)
        .size(w, h)
        .center()
        .fill(p.bg.alpha(0.72))
        .child(dialog)
}

#[cfg(test)]
#[path = "session/interruption_tests.rs"]
mod interruption_tests;

#[cfg(test)]
#[path = "session/open_path_tests.rs"]
mod open_path_tests;

#[cfg(test)]
#[path = "session/malformed_import_tests.rs"]
mod malformed_import_tests;

#[cfg(test)]
#[path = "session/transition_cancel_tests.rs"]
mod transition_cancel_tests;

#[cfg(test)]
#[path = "session/stale_open_dialog_tests.rs"]
mod stale_open_dialog_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    #[cfg(all(feature = "workspace-experimental", any(unix, windows)))]
    #[test]
    fn recovery_review_dirty_prompt_rejects_replacement_before_relink() -> anyhow::Result<()> {
        use std::{env, fs, process::Command};

        // Both Welcome and Save As touch the profile. Isolate before Studio::new,
        // with the eligible recent beside (not inside) the child's temp tree.
        const CASE: &str = "RIZZ_TEST_REVIEW_DIRTY_CHOICE";
        if let Ok(choice) = env::var(CASE) {
            let root = env::current_dir()?;
            anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
            anyhow::ensure!(env::temp_dir() == root.join("tmp"));
            reviewed_replacement(&root, &choice)?;
            fs::write(root.join("passed"), [])?;
            return Ok(());
        }
        for choice in ["review-original", "review-checkpoint"] {
            let dir = env::temp_dir().join(format!("dirty-review-{}", rizz_core::ProjectId::new()));
            fs::create_dir(&dir)?;
            let root = rizz_persist::paths::canonical_path(&dir)?;
            let tmp = root.join("tmp");
            fs::create_dir(&tmp)?;
            let status = Command::new(env::current_exe()?)
                .args([
                    "--exact",
                    "session::tests::recovery_review_dirty_prompt_rejects_replacement_before_relink",
                ])
                .current_dir(&root)
                .env(CASE, choice)
                .envs(["TMPDIR", "TMP", "TEMP"].map(|k| (k, &tmp)))
                .envs(
                    [
                        "HOME",
                        "USERPROFILE",
                        "LOCALAPPDATA",
                        "APPDATA",
                        "XDG_DATA_HOME",
                        "XDG_CONFIG_HOME",
                    ]
                    .map(|k| (k, &root)),
                )
                .status();
            let ran = root.join("passed").is_file();
            let _ = fs::remove_dir_all(dir);
            anyhow::ensure!(status?.success() && ran, "{choice} failed in isolation");
        }
        Ok(())
    }

    #[cfg(all(feature = "workspace-experimental", any(unix, windows)))]
    fn reviewed_replacement(root: &Path, choice: &str) -> anyhow::Result<()> {
        use rizzdaw_rune::controller::{recovery::Recovery, relink::Repair};
        use std::{
            fs,
            time::{Duration, Instant},
        };

        fn wait(rt: &mut Runtime<Studio>, key: &str) -> anyhow::Result<()> {
            let limit = Instant::now() + Duration::from_secs(10);
            loop {
                rt.frame(0.16);
                if rt.find(key).is_some() && rt.state.welcome.as_ref().is_some_and(|w| w.idle()) {
                    return Ok(());
                }
                anyhow::ensure!(Instant::now() < limit, "missing {key}: {}", rt.state.notice);
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        let audio = root.join("Verse.wav");
        let wav = include_bytes!("../../../../examples/afterglow/break.wav");
        fs::write(&audio, wav)?;
        let song = root.join("Saved.rizz");
        let substitute = root.join("Different edit.rizz");
        {
            let seed = Controller::create(&root.join("Seed.rizz"))?;
            let mut ctl = Controller::open(&seed, true)?;
            let track = ctl.project().tracks()[0].id();
            ctl.import_audio(&audio, track, 0)?;
            ctl.save_as(&song)?;
            ctl.set_tempo(173.)?;
            let mut recovery = Recovery::default();
            assert!(recovery.snapshot(&ctl)?);
            let limit = Instant::now() + Duration::from_secs(10);
            while recovery.next_wake().is_some() {
                anyhow::ensure!(Instant::now() < limit, "checkpoint did not settle");
                recovery.tick_result(&ctl)?;
                std::thread::sleep(Duration::from_millis(5));
            }
            ctl.set_tempo(151.)?;
            ctl.save_as(&substitute)?;
        }
        // The substitute shares the project ID and offline media. An unguarded
        // repair inspection would have something real to show, not a parse error.
        let moved = root.join("Moved.wav");
        fs::rename(&audio, &moved)?;
        assert!(Repair::inspect(&substitute)?.is_some());
        let replacement = fs::read(&substitute)?;
        let active = Controller::create(&root.join("Rune Backup Active.rizz"))?;
        let baseline = fs::read(&active)?;
        let mut studio = Studio::new(Score::load(&active, true)?);
        assert!(studio.target.is_none());
        studio.song.ctl.set_tempo(137.)?;
        let edit = studio.song.doc().clone();
        let session = studio.session_id;
        studio.layout.recents.record(&song);
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, crate::view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        wait(&mut rt, "welcome-review-0")?;
        let offers = rt.state.welcome.as_ref().unwrap().offers();
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].source, song);
        let checkpoint = offers[0].checkpoint.clone();
        let save_first = choice == "review-checkpoint";
        let (selected, other) = if save_first {
            (&checkpoint, &song)
        } else {
            (&song, &checkpoint)
        };
        let reviewed = fs::read(selected)?;
        let untouched = fs::read(other)?;
        assert_ne!(reviewed, replacement);
        rt.click("welcome-review-0");
        wait(&mut rt, choice)?;
        rt.click(choice);
        wait(&mut rt, "unsaved")?;
        assert!(
            matches!(&rt.state.prompt, Some(Transition::Reviewed(path, hash))
            if path == selected && *hash == blake3::hash(&reviewed))
        );

        let saved = root.join("My work.rizz");
        if save_first {
            rt.click("save-and-continue");
        }
        // Replace only after the real review worker has handed the decision
        // to the prompt (and, on the checkpoint path, to the Save As chooser).
        let retained = root.join("Retained.rizz");
        fs::rename(selected, &retained)?;
        fs::rename(&substitute, selected)?;
        if save_first {
            rt.resolve_file_dialog(Some(saved.clone())).unwrap();
        } else {
            rt.click("discard");
        }
        rt.frame(0.16);
        assert!(rt.state.prompt.is_none());
        assert!(
            rt.state.notice.contains("changed since review"),
            "{}",
            rt.state.notice
        );
        assert_eq!(rt.state.session_id, session);
        assert_eq!(rt.state.song.doc(), &edit);
        assert!(rt.state.page != Page::Relink);
        assert!(rt.find("welcome-screen").is_some());
        assert!(rt.find("relink").is_none() && rt.find("relink-locate").is_none());
        if save_first {
            assert_eq!(rt.state.song.ctl.source(), saved);
            assert!(!rt.state.dirty() && rt.state.target.is_some());
            assert_eq!(Controller::open(&saved, true)?.project(), &edit);
        } else {
            assert_eq!(rt.state.song.ctl.source(), active);
            assert!(rt.state.dirty() && rt.state.target.is_none());
            assert!(!saved.exists());
        }
        assert_eq!(fs::read(active)?, baseline);
        assert_eq!(fs::read(retained)?, reviewed);
        assert_eq!(fs::read(selected)?, replacement);
        assert_eq!(fs::read(other)?, untouched);
        assert_eq!(fs::read(moved)?.as_slice(), wav.as_slice());
        Ok(())
    }

    #[test]
    fn save_choosers_suggest_the_same_project_name() {
        let dir = Path::new("sessions.rizz");
        for (input, expected) in [
            ("Mix", "Mix.rizz"),
            ("Mix.v2.json", "Mix.v2.rizz"),
            ("Mix.rizz.json", "Mix.rizz"),
            ("Mix.RIZZ.JSON", "Mix.RIZZ"),
            ("Mix.rizz.rizz.json", "Mix.rizz.rizz"),
            ("Mix.rizz.rizz", "Mix.rizz.rizz"),
            (".rizz", "Untitled.rizz"),
            ("   ", "Untitled.rizz"),
        ] {
            for intent in [SaveIntent::SaveAs, SaveIntent::SaveAndContinue] {
                let options = save_options(&dir.join(input), intent);
                assert_eq!(options.directory.as_deref(), Some(dir));
                assert_eq!(options.file_name.as_deref(), Some(expected));
            }
        }
        let new = save_options(&dir.join("Mix.rizz"), SaveIntent::New);
        assert_eq!(new.directory, Some(crate::projects_dir()));
        assert_eq!(new.file_name.as_deref(), Some("Untitled.rizz"));
    }

    #[test]
    fn chooser_only_supplies_a_missing_extension() {
        for (choice, expected) in [
            ("dir/  曲  ", "dir/  曲  .rizz"),
            ("dir/.hidden", "dir/.hidden.rizz"),
            ("dir/Mix.RiZz", "dir/Mix.RiZz"),
            ("dir/Mix.rizz.rizz", "dir/Mix.rizz.rizz"),
            ("dir/.rizz.rizz", "dir/.rizz.rizz"),
            ("dir/Mix.rizz.json", "dir/Mix.rizz.json"),
            ("dir/Mix.wav", "dir/Mix.wav"),
        ] {
            let path = chosen_project_path(choice.into()).unwrap();
            assert_eq!(path.as_os_str(), expected);
        }
    }

    #[test]
    fn chooser_rejects_missing_names_before_adding_an_extension() {
        for choice in [
            "",
            ".",
            "..",
            "dir/",
            "dir/.",
            "dir/\t \u{2003}",
            "dir/.rizz",
            "dir/  .RIZZ",
        ] {
            assert!(chosen_project_path(choice.into()).is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn chooser_preserves_non_utf8_paths() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        for choice in [b"\xfe/\xff".as_slice(), b"\xfe/\xff.rizz"] {
            let path = chosen_project_path(OsStr::from_bytes(choice).into()).unwrap();
            assert_eq!(path.as_os_str().as_bytes(), b"\xfe/\xff.rizz");
        }
    }

    fn root() -> PathBuf {
        std::env::temp_dir().join(format!("rune-appearance-transition-{}", std::process::id()))
    }

    fn isolated_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rune-save-adopt-{name}-{}", std::process::id()))
    }

    /// Recents-sensitive tests cannot use the temp dir or the adopt/studio
    /// prefixes: both are filtered out of recent-project history by design.
    fn recents_scratch(name: &str) -> PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("recents-scratch-{name}-{}", std::process::id()))
    }

    fn transition_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        transition_buttons(root())
    }

    /// The audio-memory transition tests get their own button paths and
    /// directories: sharing the appearance test's `root()` targets made the
    /// outcome depend on parallel scheduling — exactly the race the adoption
    /// test's isolation already documents.
    fn audio_memory_transition_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        transition_buttons(isolated_root("audio-memory-transition"))
    }

    fn silence_transition_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        transition_buttons(isolated_root("silence-transition"))
    }

    fn transition_buttons(root: PathBuf) -> El {
        let open_for_button = root.join("open-target.rizz");
        let new_for_button = root.join("new-target.rizz");
        el().size(200., 80.)
            .child(el().key("test-open-project").size(80., 30.).on_press(
                move |s: &mut Studio, tx: &mut Tx| {
                    s.proceed(Transition::Open(open_for_button.clone()), tx);
                },
            ))
            .child(
                el().key("test-new-project")
                    .size(80., 30.)
                    .absolute(0., 40.)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        s.proceed(Transition::New(new_for_button.clone(), None), tx);
                    }),
            )
    }

    /// The adoption test needs its own button paths: sharing the appearance
    /// test's `root()` targets made the outcome depend on parallel scheduling.
    fn adoption_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        let open_for_button = isolated_root("in-place").join("open-target.rizz");
        el().size(200., 40.)
            .child(el().key("test-adopt-open").size(80., 30.).on_press(
                move |s: &mut Studio, tx: &mut Tx| {
                    s.proceed(Transition::Open(open_for_button.clone()), tx);
                },
            ))
    }

    fn json_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        let json = isolated_root("interchange").join("interchange.rizz.json");
        el().size(200., 80.)
            .child(el().key("test-open-json").size(80., 30.).on_press(
                move |s: &mut Studio, tx: &mut Tx| {
                    s.proceed(Transition::Open(json.clone()), tx);
                },
            ))
    }

    #[test]
    fn cancelled_template_cannot_rewrite_the_next_opened_project() -> anyhow::Result<()> {
        let root = isolated_root("cancel-template");
        std::fs::create_dir_all(&root)?;
        let source = Controller::create(&root.join("source.rizz"))?;
        let other = Controller::create(&root.join("other.rizz"))?;
        let before = std::fs::read(&other)?;
        let mut studio = Studio::new(Score::load(&source, true)?);
        let track = studio.song.doc().tracks()[0].id();
        studio.run(|ctl| ctl.rename_track(track, "Unsaved").map(drop));
        studio.pending_template = crate::templates::by_id("electronic");
        let mut rt = Runtime::new(studio, transition_view, (200., 80.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, tx| save_dialog(s, tx, true));
        let unused = root.join("abandoned.rizz");
        rt.resolve_file_dialog(Some(unused.clone())).unwrap();
        rt.frame(0.016);
        assert!(matches!(
            rt.state.prompt,
            Some(Transition::New(_, Some("electronic")))
        ));
        rt.state.prompt = None;
        assert!(rt.state.dirty());
        assert!(!unused.exists());
        rt.update(|s, tx| s.proceed(Transition::Open(other.clone()), tx));
        assert_eq!(rt.state.song.doc().tracks().len(), 1);
        assert_eq!(rt.state.song.doc().tracks()[0].name(), "Audio 1");
        assert_eq!(std::fs::read(other)?, before);
        drop(rt);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    /// Opening and creating projects replace the whole Studio state. Theme
    /// and accent are app preferences, so they must be carried across that
    /// replacement rather than reverting to layout defaults.
    #[test]
    fn appearance_survives_project_open_and_new() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let root = root();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let open_path = root.join("open-target.rizz");
        Controller::create(&open_path)?;

        let mut studio = Studio::new(Score::load(&source, true)?);
        studio.set_style(Style::Instrument);
        studio.set_accent(Some(Accent::Rose));
        let mut rt = Runtime::new(studio, transition_view, (200., 80.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("test-open-project");
        rt.frame(0.016);
        assert!(matches!(rt.state.style, Style::Instrument));
        assert_eq!(rt.state.layout.theme, Direction::Instrument);
        assert_eq!(rt.state.layout.accent, Some(Accent::Rose));

        rt.click("test-new-project");
        rt.frame(0.016);
        assert!(matches!(rt.state.style, Style::Instrument));
        assert_eq!(rt.state.layout.theme, Direction::Instrument);
        assert_eq!(rt.state.layout.accent, Some(Accent::Rose));
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// (a) A missing projects directory is created and then selected for
    /// new=true — the exact fresh-profile sequence: the home did not exist,
    /// preparation creates it, and the dialog targets it.
    #[test]
    fn missing_project_home_is_created_and_selected_for_new() -> anyhow::Result<()> {
        let root = isolated_root("home-create");
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("nested").join("RizzDAW Projects");
        assert!(!home.exists(), "precondition: no project home");
        super::prepare_project_home(&home).map_err(anyhow::Error::msg)?;
        assert!(home.is_dir(), "the missing project home is created");
        // Selection: dialog_directory proves new projects target the project
        // home; both sides resolve through the same projects_dir().
        let dir = super::dialog_directory(true, None);
        assert!(
            dir.ends_with("RizzDAW Projects"),
            "new projects select the project home: {dir:?}"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// (b) When the project home cannot be created the musician sees a
    /// visible refusal — the dialog never silently falls back to the
    /// last-used folder.
    #[test]
    fn uncreateable_project_home_surfaces_a_visible_refusal() -> anyhow::Result<()> {
        let root = isolated_root("home-refuse");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let home = root.join("RizzDAW Projects");
        // A regular file squatting on the path makes directory creation fail.
        std::fs::write(&home, b"not a directory")?;
        let Err(msg) = super::prepare_project_home(&home) else {
            panic!("creation over a squatting file must fail");
        };
        assert!(
            msg.contains("cannot create the project home"),
            "the refusal names the failure: {msg}"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// The remembered output is live memory flushed debounced: opening or
    /// creating a project seconds after an Apply must not revert the choice
    /// to whatever layout.json last reached disk. The rebuild carries the
    /// live copy, exactly like recents and startup preferences.
    #[test]
    fn remembered_output_survives_project_open_and_new() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let root = isolated_root("audio-memory-transition");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let open_path = root.join("open-target.rizz");
        Controller::create(&open_path)?;

        let mut studio = Studio::new(Score::load(&source, true)?);
        studio.layout.audio_device_id = Some("{00000000-0000-0000-0000-000000000000}.bogus".into());
        studio.layout.audio_device_name = Some("Ghost USB DAC ZZ9".into());
        studio.layout.audio_sample_rate = Some(96000);
        studio.layout.audio_buffer_size = Some(256);
        let mut rt = Runtime::new(
            studio,
            audio_memory_transition_view,
            (200., 80.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("test-open-project");
        rt.frame(0.016);
        assert_eq!(
            rt.state.layout.audio_device_name.as_deref(),
            Some("Ghost USB DAC ZZ9"),
            "the live memory must not revert to the stale disk copy on open"
        );
        assert_eq!(rt.state.layout.audio_sample_rate, Some(96000));
        assert_eq!(rt.state.layout.audio_buffer_size, Some(256));

        rt.click("test-new-project");
        rt.frame(0.016);
        assert_eq!(
            rt.state.layout.audio_device_name.as_deref(),
            Some("Ghost USB DAC ZZ9"),
            "the live memory must not revert to the stale disk copy on new"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// A musician starting a new project while the bundled demo is open
    /// must land in their own project home, never beside the install tree.
    #[test]
    fn new_project_dialog_starts_in_project_home_not_beside_the_demo() {
        // The welcome screen sits on top of the bundled demo inside the
        // install tree; a new project must never default there.
        let demo_dir = std::path::Path::new(r"C:\Program Files\RizzDAW\examples\night-market");
        let dir = super::dialog_directory(true, Some(demo_dir));
        assert!(
            dir.ends_with("RizzDAW Projects"),
            "new projects default to the project home: {dir:?}"
        );
        assert!(
            !dir.starts_with(demo_dir),
            "never beside the open demo session: {dir:?}"
        );
        // Save-as is unchanged: the session's own directory.
        let save_as = super::dialog_directory(false, Some(demo_dir));
        assert_eq!(save_as, demo_dir);
    }

    /// Deliberate silence is a choice that survives project transitions: the
    /// rebuild must neither drop the flag nor probe hardware reapplying the
    /// remembered output. Automatic null fallback is the opposite — an
    /// accident to recover from — and never suppresses the retry.
    #[test]
    fn explicit_silence_survives_project_open_untouched() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let root = isolated_root("silence-transition");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let open_path = root.join("open-target.rizz");
        Controller::create(&open_path)?;

        let mut studio = Studio::new(Score::load(&source, true)?);
        studio.layout.audio_device_id = Some("{00000000-0000-0000-0000-000000000000}.bogus".into());
        studio.layout.audio_device_name = Some("Ghost USB DAC ZZ9".into());
        studio.null_explicit = true;
        let mut rt = Runtime::new(
            studio,
            silence_transition_view,
            (200., 80.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("test-open-project");
        rt.frame(0.016);
        assert!(
            rt.state.null_explicit,
            "deliberate silence must survive the session rebuild"
        );
        assert!(
            !rt.state
                .notice
                .contains("Remembered audio output unavailable"),
            "no hardware probe ran while explicitly silent: {}",
            rt.state.notice
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// A musician opening a native project expects Ctrl+S to save in place.
    /// Opening must adopt the verified save target, and the in-place save
    /// must succeed through the pinned backup-and-replace machinery.
    #[test]
    fn open_adopts_save_target_and_saves_in_place() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let root = isolated_root("in-place");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let open_path = root.join("open-target.rizz");
        Controller::create(&open_path)?;

        let studio = Studio::new(Score::load(&source, true)?);
        let mut rt = Runtime::new(studio, adoption_view, (200., 40.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("test-adopt-open");
        rt.frame(0.016);
        // When adoption fails the constructor fails closed and swallows the
        // reason — re-probe the same controller here so a failure names its
        // own cause instead of forcing a guess across environments.
        let detail = if rt.state.target.is_some() {
            String::new()
        } else if !crate::adoptable_source(rt.state.song.ctl.source()) {
            "source is not an adoptable plain file".to_string()
        } else {
            match rizzdaw_rune::controller::save::SaveTarget::adopt(&rt.state.song.ctl) {
                Ok(_) => "independent re-adoption succeeded — the constructor-time attempt must have raced outside interference".to_string(),
                Err(e) => format!("re-adoption fails the same way: {e:#}"),
            }
        };
        assert!(
            rt.state.target.is_some(),
            "opening a native .rizz must adopt the save target — {detail}"
        );
        // The session must be editing exactly the file that was selected —
        // not an alias, a canonicalized sibling or a recovery artifact.
        assert_eq!(
            rt.state.song.ctl.source(),
            std::path::absolute(&open_path)?,
            "the opened source must be the selected file"
        );
        // A real document edit, saved in place, must survive a reopen.
        let track = rt.state.song.ctl.project().tracks()[0].id();
        rt.state
            .run(|c| c.rename_track(track, "Adopted In Place").map(|_| ()));
        let target = rt.state.target.as_mut().expect("adopted target");
        target
            .save(&mut rt.state.song.ctl)
            .expect("in-place save through the adopted target");
        let reopened = Controller::open_preserving(&open_path, true)?;
        assert_eq!(
            reopened.project().tracks()[0].name(),
            "Adopted In Place",
            "the in-place save must persist the edit into the original file"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// Interchange input cannot be overwritten in the native format, so it
    /// must not be adopted: Ctrl+S keeps the explicit Save As flow there.
    #[test]
    fn interchange_open_is_not_adopted() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let root = isolated_root("interchange");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let json_path = root.join("interchange.rizz.json");
        std::fs::copy(&source, &json_path)?;

        let studio = Studio::new(Score::load(&source, true)?);
        let mut rt = Runtime::new(studio, json_view, (200., 80.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("test-open-json");
        rt.frame(0.016);
        assert!(
            rt.state.target.is_none(),
            "interchange .rizz.json input must not adopt a save target"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// Dirty-close Save on an interchange project: the save-as-for-transition
    /// dialog must complete the save, clear dirty and continue the pending close.
    /// Regression for the silent-drop deadlock Windows QA confirmed at `0d6af6dc`
    /// (7825142334): the generic save dialog correctly ignores results while a
    /// prompt is pending, so reusing it here discarded the save entirely. The
    /// harness button invokes the same `save_and_continue` the dialog wires.
    fn dirty_close_view(_: &Studio, _: &mut Cx<Studio>) -> El {
        el().size(200., 40.)
            .child(el().key("test-save-continue").size(80., 30.).on_press(
                |s: &mut Studio, tx: &mut Tx| {
                    save_and_continue(s, tx);
                },
            ))
    }

    #[test]
    fn approved_exit_persists_the_last_layout_change() -> anyhow::Result<()> {
        for close in [false, true] {
            let root = std::env::temp_dir().join(format!("exit-{}", rizz_core::ProjectId::new()));
            std::fs::create_dir(&root)?;
            let path = Controller::create(&root.join("Session.rizz"))?;
            let mut s = Studio::new(Score::load(&path, true)?);
            let config = root.join("config");
            s.paths.local = config.clone();
            let mut rt = Runtime::new(s, dirty_close_view, (200., 40.), Env::new(true, 1.));
            rt.frame(0.);
            rt.state.layout.browser_open = false;
            rt.state.layout.mark();
            rt.state.layout.flush(&config);
            assert!(config.join("layout.json").is_file());
            rt.state.layout.browser_open = true;
            rt.state.layout.mark();
            if close {
                let track = rt.state.song.doc().tracks()[0].id();
                rt.state.run(|c| c.rename_track(track, "Draft").map(drop));
                rt.update(|s, tx| s.request(Transition::Close, tx));
                assert!(!rt.state.allow_close);
                assert!(!crate::layout::Layout::load(&config).browser_open);
                // Confirm Don't save: discard song edits, not workspace preferences.
                rt.update(|s, tx| {
                    let action = s.prompt.take().expect("dirty-close prompt");
                    s.proceed(action, tx);
                });
            } else {
                rt.update(|s, tx| s.request(Transition::Quit, tx));
            }
            assert!(rt.state.allow_close);
            assert!(crate::layout::Layout::load(&config).browser_open);
        }
        Ok(())
    }

    #[test]
    fn dirty_close_save_as_completes_and_continues() -> anyhow::Result<()> {
        let root = recents_scratch("dirty-close");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;

        // Work on a private copy of the interchange demo: the verified save
        // publishes a sibling of the source by design (relative media references
        // must survive), so the target lives beside the copied project.
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let example = manifest.join("../../examples/afterglow");
        for entry in std::fs::read_dir(&example)? {
            let entry = entry?;
            if entry.path().is_file() {
                std::fs::copy(entry.path(), root.join(entry.file_name()))?;
            }
        }
        let source = root.join("Afterglow-Mix.rizz.json");
        let target = root.join("Afterglow Mine.rizz");

        let studio = Studio::new(Score::load(&source, true)?);
        // The interchange demo has no in-place save target — exactly the path
        // that deadlocked.
        assert!(studio.target.is_none());
        let mut rt = Runtime::new(studio, dirty_close_view, (200., 40.), Env::new(true, 1.));
        rt.frame(0.);
        // Dirty the project, then the close prompt arrives — same state the real
        // close_request path produces.
        let track = rt.state.song.doc().tracks()[0].id();
        rt.state.run(|c| c.rename_track(track, "Mine").map(drop));
        rt.state.prompt = Some(Transition::Close);
        rt.frame(0.016);

        rt.update(save_and_continue);
        rt.frame(0.016);
        rt.state.prompt = Some(Transition::Quit);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert!(rt.state.dirty());
        assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
        assert!(!target.exists());
        rt.state.prompt = Some(Transition::Close);

        // Neither cancellation nor an empty name may save or consume Close.
        for answer in [None, Some(root.join(".rizz")), Some(root.join("   "))] {
            rt.update(save_and_continue);
            rt.frame(0.016);
            rt.resolve_file_dialog(answer).unwrap();
            rt.frame(0.016);
            assert!(rt.state.dirty());
            assert!(matches!(rt.state.prompt, Some(Transition::Close)));
            assert!(!rt.state.allow_close);
            assert!(rt.state.target.is_none());
            assert!(!root.join(".rizz.rizz").exists());
            assert!(!root.join("   .rizz").exists());
        }

        // A retry with an extensionless name still saves and continues.
        rt.click("test-save-continue");
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(root.join("Afterglow Mine")))
            .unwrap();
        rt.frame(0.016);
        rt.frame(0.1);

        assert!(rt.state.target.is_some());
        assert!(!rt.state.dirty());
        assert!(
            target.is_file(),
            "the save actually wrote the project file — notice: {}",
            rt.state.notice
        );
        assert!(
            target.metadata()?.len() > 0,
            "the file is not zero bytes — notice: {}",
            rt.state.notice
        );
        assert!(
            rt.state.prompt.is_none(),
            "the pending close continued after the save"
        );
        assert!(
            rt.state.allow_close,
            "the close transition proceeded rather than deadlocking"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn relocation_replaces_stale_recent_entry() -> anyhow::Result<()> {
        let root = recents_scratch("relocation");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let relocated = root.join("relocated-copy.rizz");
        {
            let _ctl = Controller::create(&relocated)?;
        }
        // A checkout under the OS temporary directory is itself transient.
        // Seed a normal missing recent independently of the checkout location.
        let missing = Path::new(if cfg!(windows) { "C:/Songs" } else { "/Songs" })
            .join("missing-original.rizz");

        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut studio = Studio::new(Score::load(&source, true)?);
        studio.layout.recents.entries.clear();
        studio.layout.recents.record(&missing);
        studio.layout.recents.set_pinned(&missing, true);
        assert!(studio.layout.recents.entries[0].pinned);
        let mut rt = Runtime::new(studio, dirty_close_view, (200., 40.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, tx| locate(s, tx, missing.clone()));
        rt.frame(0.016);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.update(open);
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(source)).unwrap();
        rt.frame(0.016);
        assert_eq!(rt.state.layout.recents.entries[0].path, missing);

        rt.update(|s, tx| locate(s, tx, missing.clone()));
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(relocated.clone())).unwrap();
        rt.frame(0.016);
        rt.frame(0.1);

        assert_eq!(rt.state.song.ctl.source(), relocated);
        let entries = &rt.state.layout.recents.entries;
        assert!(entries[0].pinned);
        if relocated.starts_with(std::env::temp_dir()) {
            assert_eq!(entries[0].path, missing);
            assert!(!entries.iter().any(|e| e.path == relocated));
        } else {
            assert_eq!(entries[0].path, relocated);
            assert!(!entries.iter().any(|e| e.path == missing));
        }
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }
}
