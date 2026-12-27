//! Portal-independent project paths. A draft is a one-shot continuation of
//! the same request as the native chooser, including a pending dirty prompt.
use super::{
    Palette, Path, PathBuf, Studio, Transition, Tx, chosen_project_path, open_chosen, publish_as,
};
use crate::notes::MidiFile;
use rizz_core::ProjectId;
use rune::{El, FileDialogOptions, Key, KeyEvent, TextEdit, TextStyle, el, text_input};

#[derive(Default)]
pub(crate) struct PathState {
    // A continuation token only. Portals can leave it outstanding forever.
    chooser: Option<ProjectId>,
    midi_window: Option<String>,
    draft: Option<Draft>,
    pub(crate) show_paths: bool,
    footer_save: bool,
    pub(super) retry_name: Option<String>,
}

impl PathState {
    pub(crate) fn active(&self) -> bool {
        self.draft.is_some()
    }

    pub(crate) fn owns_keyboard(&self, tx: &Tx) -> bool {
        self.active()
            || self.midi_window.as_deref() == Some(tx.window_key().unwrap_or("studio-main"))
    }

    pub(super) fn invalidate(&mut self) {
        self.chooser = None;
        self.midi_window = None;
    }
}

pub(super) struct Ticket {
    id: ProjectId,
    pub(super) session: ProjectId,
    pending: Option<Transition>,
    revision: u64,
    source: PathBuf,
}

impl Ticket {
    pub(super) fn begin(s: &mut Studio) -> Self {
        let id = ProjectId::new();
        s.project_path.invalidate();
        s.project_path.chooser = Some(id);
        Self {
            id,
            session: s.session_id,
            pending: s.prompt.clone(),
            revision: s.song.ctl.document_revision(),
            source: s.song.ctl.source().to_owned(),
        }
    }

    pub(super) fn accept(&self, s: &mut Studio) -> bool {
        if s.project_path.chooser != Some(self.id) || s.session_id != self.session {
            return false;
        }
        s.project_path.invalidate();
        s.prompt == self.pending
    }

    pub(super) fn current_for(&self, s: &mut Studio, action: &Action) -> bool {
        if self.revision != s.song.ctl.document_revision() || self.source != s.song.ctl.source() {
            s.notice = match action {
                Action::Open(_) => "Project changed while choosing a file · retry Open",
                Action::New(_) => "Project changed while choosing a name · retry New",
                Action::Recovery => "Project changed · retry Find recovery",
                Action::Save => "Project changed while choosing a destination · retry Save",
                Action::Collect => "Project changed while choosing a folder · retry Collect",
                Action::Midi(_) => "Project changed · retry MIDI transfer",
            }
            .into();
            return false;
        }
        match action {
            Action::Midi(request) => request.ready(s),
            _ => true,
        }
    }
}

pub(super) enum Action {
    Midi(MidiFile),
    New(Option<&'static str>),
    Open(Option<PathBuf>),
    Recovery,
    Save,
    Collect,
}

impl Action {
    fn project_file(save: bool) -> Self {
        if save { Self::Save } else { Self::Open(None) }
    }
}

struct Draft {
    ticket: Ticket,
    action: Action,
    edit: TextEdit,
    message: String,
    copy_suggestion: Option<PathBuf>,
    rejected: Option<String>,
    confirm_copy: bool,
}

impl Draft {
    fn feedback_current(&self) -> bool {
        self.rejected
            .as_ref()
            .is_none_or(|text| text == &self.edit.text)
    }

    fn is_suggested_copy(&self, path: &Path) -> bool {
        let Some(copy) = &self.copy_suggestion else {
            return false;
        };
        copy.file_name()
            .zip(path.file_name())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            && (copy.parent() == path.parent() || super::same_folder(copy, path))
    }
}

const FIELD: &str = "project-path";
const DIALOG: &str = "project-path-dialog";

impl Studio {
    /// Called before the focused control (possibly still the piano roll).
    /// Rune skips capture during IME preedit. Leave ordinary field edits,
    /// Tab traversal and button activation to the mounted dialog itself.
    pub(crate) fn capture_path_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        // Shared windows see the same draft, but only Studio mounts it. Never
        // select its contents or request its focus from a floating panel.
        if self.project_path.active()
            && crate::float::Panel::from_window_key(tx.window_key()).is_some()
        {
            return !tx.text_focused();
        }
        if self.project_path.chooser.is_some()
            && event.key == Key::Escape
            && (self.project_path.midi_window.is_none() || self.project_path.owns_keyboard(tx))
        {
            // Retire a late reply without clearing a dirty prompt or recovery
            // draft underneath. An unrelated editor still gets its Escape.
            self.project_path.invalidate();
            if tx.text_focused() && !tx.focus_within(FIELD) {
                return false;
            }
            tx.cancel_pointer();
            tx.instant();
            return true;
        }
        let Some(draft) = &self.project_path.draft else {
            // Shield the MIDI opener from keys meant for its picker. Ordinary
            // project tickets don't disable shortcuts or manual path entry.
            return self.project_path.owns_keyboard(tx) && !tx.text_focused();
        };
        let id = draft.ticket.id;
        if event.key == Key::Escape {
            cancel(self, tx, id);
            return true;
        }
        if !crate::extended_modifier(tx) && event.edit_command_on(tx.key_platform()) == Some('a') {
            // The dialog has one field. Select it even from an action button
            // or before the first commit has moved focus from the opener.
            select_path(self, tx, id, false);
            return true;
        }
        !tx.focus_within(DIALOG)
    }
}

pub(super) fn fallback(s: &mut Studio, tx: &mut Tx, ticket: Ticket, action: Action, error: String) {
    if !ticket.current_for(s, &action) {
        return;
    }
    // A native failure can arrive after another gesture has already started.
    crate::notes::interrupt_pointer(s);
    let suggested = match &action {
        Action::Open(missing) => missing.clone(),
        Action::New(_) => Some(crate::projects_dir().join(super::UNTITLED)),
        Action::Recovery | Action::Midi(_) => None,
        Action::Collect => ticket.source.parent().map(Path::to_owned),
        Action::Save => ticket.source.parent().map(|dir| {
            // Don't propagate a reserved recovery/backup name to the new
            // project: it would never acquire an in-place Save target.
            let name = super::suggested_name(&ticket.source);
            let stem = name
                .as_deref()
                .map(Path::new)
                .and_then(Path::file_stem)
                .and_then(|stem| stem.to_str())
                .filter(|_| !crate::recents::is_internal_path(&ticket.source))
                .unwrap_or("Project");
            dir.join(format!("{stem} - Copy.rizz"))
        }),
    };
    // A native retry contributes only a filename, never a new folder or
    // approval of the generated Copy. Don't reconstruct non-UTF-8 paths.
    let retry = if matches!(action, Action::Save) {
        s.project_path
            .retry_name
            .take()
            .map(|name| ticket.source.with_file_name(name))
    } else {
        None
    };
    let text = retry
        .as_deref()
        .or(suggested.as_deref())
        .and_then(Path::to_str)
        .filter(|s| !s.contains(['\n', '\r']))
        .unwrap_or_default();
    let mut edit = TextEdit::new(text);
    let new = matches!(action, Action::New(_));
    edit.set_selection(if new { filename_start(text) } else { 0 }, text.len());
    let message = if error.is_empty() {
        error
    } else if new {
        "File chooser unavailable. Type a name or select the full path.".into()
    } else {
        format!("File chooser unavailable. Enter the path below. {error}")
    };
    s.project_path.draft = Some(Draft {
        ticket,
        copy_suggestion: if matches!(action, Action::Save) {
            suggested
        } else {
            None
        },
        rejected: (new && !message.is_empty()).then(|| edit.text.clone()),
        confirm_copy: false,
        action,
        edit,
        message,
    });
    // An asynchronous error can arrive after a different press began.
    tx.cancel_pointer();
    tx.focus(FIELD, false);
    tx.instant();
}

fn begin_manual(s: &mut Studio, tx: &mut Tx, action: Action, continuing: bool) {
    if s.wait_for_save() || s.project_path.active() || s.prompt.is_some() != continuing {
        return;
    }
    crate::link::before_chooser(s);
    let ticket = Ticket::begin(s);
    s.project_path.invalidate();
    fallback(s, tx, ticket, action, String::new());
}

// A portal can report Cancel or never reply. Allow explicit creation from
// Open path without reinterpreting Cancel or reviving an abandoned template.
fn new_instead(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    let Some(draft) = s
        .project_path
        .draft
        .take_if(|d| d.ticket.id == id && matches!(d.action, Action::Open(None)))
    else {
        return;
    };
    if draft.ticket.session != s.session_id
        || draft.ticket.pending != s.prompt
        || !draft.ticket.current_for(s, &Action::New(None))
    {
        return;
    }
    if let Err(message) = super::prepare_project_home(&crate::projects_dir()) {
        s.notice = message;
        return;
    }
    begin_manual(s, tx, Action::New(None), false);
}

pub(crate) fn find_recovery(s: &mut Studio, tx: &mut Tx) {
    if s.welcome.as_ref().is_some_and(|w| w.can_find()) {
        begin_manual(s, tx, Action::Recovery, false);
    }
}

// The path field stays available even if a missing portal reports Cancel.
// A late reply must own both the chooser slot and this particular draft.
fn browse_original(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    if !s
        .project_path
        .draft
        .as_ref()
        .is_some_and(|d| d.ticket.id == id && matches!(d.action, Action::Recovery))
    {
        return;
    }
    let ticket = Ticket::begin(s);
    let options = FileDialogOptions {
        title: "Find recovery — choose the original project".into(),
        ..Default::default()
    }
    .filter("RizzDAW project", &["rizz", "json"]);
    tx.open_file(options, move |s: &mut Studio, answer, tx| {
        if !ticket.accept(s) {
            return;
        }
        let Some(draft) = s.project_path.draft.as_mut().filter(|d| d.ticket.id == id) else {
            return;
        };
        match answer {
            Ok(Some(path)) => submit_path(s, tx, id, Some(path)),
            Ok(None) => tx.focus(FIELD, false),
            Err(error) => {
                draft.message =
                    format!("Chooser unavailable. Enter the original project path. {error}");
                tx.focus(FIELD, false);
            }
        }
    });
}

impl Studio {
    /// Both directions share the project chooser slot, so a delayed reply
    /// cannot act on a newer draft, even with the same clip still selected.
    pub(crate) fn choose_midi(
        &mut self,
        tx: &mut Tx,
        options: FileDialogOptions,
        request: MidiFile,
    ) {
        if self.prompt.is_some() || self.project_path.active() || !request.ready(self) {
            return;
        }
        tx.cancel_pointer();
        crate::link::before_chooser(self);
        let ticket = Ticket::begin(self);
        self.project_path.midi_window = Some(tx.window_key().unwrap_or("studio-main").to_owned());
        let save = request.exporting();
        let reply = move |s: &mut Studio, answer: rune::FileDialogResult, tx: &mut Tx| {
            if !ticket.accept(s) {
                return;
            }
            match answer {
                Ok(None) => {}
                Ok(Some(mut path)) => {
                    let action = Action::Midi(request);
                    if ticket.current_for(s, &action)
                        && let Action::Midi(request) = action
                    {
                        // Preserve the native Save dialog's default suffix.
                        if save && path.extension().is_none() {
                            path.set_extension("mid");
                        }
                        request.apply(s, tx, &path);
                    }
                }
                Err(error) => {
                    fallback(s, tx, ticket, Action::Midi(request), error.to_string());
                    if s.project_path.active()
                        && crate::float::Panel::from_window_key(tx.window_key()).is_some()
                    {
                        tx.focus_window("studio-main");
                    }
                }
            }
        };
        if save {
            tx.save_file(options, reply);
        } else {
            tx.open_file(options, reply);
        }
    }

    /// Share the Open/Save chooser slot: any newer project request retires
    /// a delayed folder reply, even if the same document is still mounted.
    pub(crate) fn choose_collect_folder(
        &mut self,
        tx: &mut Tx,
        options: Option<FileDialogOptions>,
    ) {
        let Some(options) = options else {
            begin_manual(self, tx, Action::Collect, false);
            return;
        };
        if self.prompt.is_some() || self.project_path.active() {
            return;
        }
        crate::link::before_chooser(self);
        let ticket = Ticket::begin(self);
        tx.open_folder(options, move |s: &mut Studio, answer, tx| match answer {
            _ if !ticket.accept(s) => {}
            Ok(Some(parent)) => {
                if ticket.current_for(s, &Action::Collect) {
                    crate::collect::collect_into(s, &parent);
                }
            }
            Ok(None) => {}
            Err(e) => fallback(s, tx, ticket, Action::Collect, e.to_string()),
        });
    }
}

fn cancel(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    if let Some(draft) = s.project_path.draft.take_if(|d| d.ticket.id == id) {
        s.project_path.invalidate();
        // Escape can dismiss the modal with a button still held above
        // the roll. Retire the press before the grid becomes interactive.
        tx.cancel_pointer();
        if s.prompt.is_some() {
            tx.focus("save-and-continue", true);
        } else if s.welcome.is_some() {
            // Return focus to the Welcome control that opened this path
            // dialog instead of a fixed anchor. Template cards and recent
            // rows stay mounted while their manual fallback is open.
            let opener = match &draft.action {
                Action::Recovery => Some("welcome-find-recovery".to_owned()),
                Action::New(Some(id)) => crate::templates::TEMPLATES
                    .iter()
                    .position(|template| template.id == *id)
                    .map(|index| format!("welcome-template-{index}")),
                Action::Open(Some(missing)) => s
                    .layout
                    .recents
                    .entries
                    .iter()
                    .position(|entry| entry.path.as_path() == missing.as_path())
                    .map(|index| format!("welcome-recent-{index}")),
                _ => None,
            };
            tx.focus(opener.unwrap_or_else(|| "welcome-open".to_owned()), true);
        }
        tx.instant();
    }
}

fn checked_path(text: &str, action: &Action) -> Result<PathBuf, &'static str> {
    let path = PathBuf::from(text);
    if !path.is_absolute() || text.contains(['\0', '\n', '\r']) {
        return Err("Enter a full local path, including the drive or leading /.");
    }
    match action {
        Action::Midi(_) => {
            // Reject network/device prefixes, including mixed UNC separators.
            #[cfg(windows)]
            let local = matches!(path.components().next(), Some(std::path::Component::Prefix(p))
                if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
            #[cfg(not(windows))]
            let local = !text.starts_with("//");
            if !local
                || !path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi")
                })
            {
                return Err("Enter a full local path ending in .mid or .midi.");
            }
            return Ok(path);
        }
        Action::Collect => {
            if !path.is_dir() {
                return Err("Enter an existing parent folder for the collected copy.");
            }
            return Ok(path);
        }
        // Recovery's worker checks the original and matching checkpoints.
        Action::Recovery => return Ok(path),
        Action::Open(_) => {
            if !path.is_file() {
                return Err("File not found or inaccessible. Check the full path.");
            }
            return Ok(path);
        }
        Action::Save | Action::New(_) => {}
    }
    if !super::local_destination(&path) {
        return Err("Enter a full local project path.");
    }
    if path.is_dir() {
        return Err("Enter a new filename inside the folder.");
    }
    chosen_project_path(path).ok_or("Enter a project name before .rizz.")
}

fn submit(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    submit_path(s, tx, id, None);
}

fn filename_start(text: &str) -> usize {
    // Rune selection offsets are bytes. Preserve the exact directory prefix.
    text.rfind(std::path::is_separator).map_or(0, |i| i + 1)
}

fn select_path(s: &mut Studio, tx: &mut Tx, id: ProjectId, name_only: bool) {
    let Some(draft) = s.project_path.draft.as_mut().filter(|d| d.ticket.id == id) else {
        return;
    };
    let text = &draft.edit.text;
    let start = if name_only { filename_start(text) } else { 0 };
    let end = text.len();
    draft.edit.set_selection(start, end);
    tx.focus(FIELD, false);
    tx.instant();
}

// Only the separate confirmation can accept the suggestion. A repeated
// Return or double click on Save As must not approve it, even during Close.
fn use_copy(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    if let Some(draft) = &s.project_path.draft
        && draft.ticket.id == id
        && draft.confirm_copy
        && draft.feedback_current()
    {
        let chosen = draft.copy_suggestion.clone();
        submit_path(s, tx, id, chosen);
    }
}

fn submit_path(s: &mut Studio, tx: &mut Tx, id: ProjectId, chosen: Option<PathBuf>) {
    let Some(mut draft) = s.project_path.draft.take_if(|d| d.ticket.id == id) else {
        return;
    };
    s.project_path.invalidate();
    tx.instant();
    let ticket = &draft.ticket;
    if ticket.session != s.session_id || ticket.pending != s.prompt {
        return;
    }
    if !ticket.current_for(s, &draft.action) {
        return;
    }
    draft.confirm_copy = false;
    let explicit_choice = chosen.is_some();
    let path = match (&draft.action, chosen) {
        (Action::Recovery, Some(path)) => Ok(path),
        _ => checked_path(&draft.edit.text, &draft.action),
    };
    match path {
        Err(reason) => draft.message = reason.into(),
        // Compare the actual sibling after supplying a missing extension.
        // Spelling the same folder through an alias is not a rename either.
        Ok(path) if !explicit_choice && draft.is_suggested_copy(&path) => {
            draft.confirm_copy = true;
            draft.message = if ticket.pending.is_some() {
                "Edit the filename, or choose Use Copy & continue to save the suggested name and continue."
            } else {
                "Edit the filename, or choose Use Copy name to save the suggested name."
            }.into();
        }
        Ok(path) => {
            match &draft.action {
                Action::Midi(request) => {
                    if request.apply(s, tx, &path) {
                        return;
                    }
                }
                Action::Recovery => {
                    let Some(welcome) = s.welcome.as_mut() else {
                        return;
                    };
                    match welcome.find_original(path) {
                        Ok(()) => {
                            tx.invalidate_memos_by_prefix("welcome-screen");
                            tx.focus("welcome-find-recovery", true);
                            return;
                        }
                        Err(reason) => {
                            draft.message = reason.into();
                            s.project_path.draft = Some(draft);
                            tx.focus(FIELD, false);
                            return;
                        }
                    }
                }
                Action::Collect => {
                    if crate::collect::collect_into(s, &path) {
                        return;
                    }
                }
                Action::Save => {
                    if publish_as(s, tx, &path, ticket.pending.is_some()) {
                        return;
                    }
                }
                Action::New(template) => {
                    let page = s.page;
                    super::request_new(s, tx, path, *template);
                    if ticket.session != s.session_id || s.prompt.is_some() || page != s.page {
                        return;
                    }
                }
                Action::Open(missing) => {
                    let page = s.page;
                    open_chosen(s, tx, path, missing.clone());
                    if ticket.session != s.session_id || s.prompt.is_some() || page != s.page {
                        return;
                    }
                }
            }
            draft.message.clone_from(&s.notice);
        }
    }
    if matches!(
        draft.action,
        Action::Save | Action::New(_) | Action::Collect
    ) {
        draft.rejected = Some(draft.edit.text.clone());
    }
    s.project_path.draft = Some(draft);
    tx.focus(FIELD, false);
}

const FOOTER: &str = "project-path-actions";
const OPEN: &str = "project-open-path";
const SAVE: &str = "project-save-path";

impl PathState {
    pub(crate) fn disclosure(&self, p: &Palette) -> El {
        let label = if self.show_paths {
            "Hide paths"
        } else {
            "File paths"
        };
        p.control("project-path-toggle", label, 86., self.show_paths, |_| {})
            .size(86. * p.scale, 22. * p.scale)
            .expanded(self.show_paths)
            .help("Show or hide manual Open and Save As when a file picker is unavailable.")
            .press_on_return()
            .on_press(|s: &mut Studio, tx: &mut Tx| {
                s.project_path.show_paths = !s.project_path.show_paths;
                tx.instant();
                tx.focus(
                    if s.project_path.show_paths {
                        FOOTER
                    } else {
                        "project-path-toggle"
                    },
                    true,
                );
            })
    }

    /// The footer is one Tab stop. Keep both named buttons independently
    /// pressable, and show the toolbar's ring on its active descendant.
    pub(crate) fn footer(&self, p: &Palette) -> El {
        let u = p.scale;
        let mut bar = el()
            .key(FOOTER)
            .role("toolbar")
            .label("Project paths")
            .help(
                "Left and Right choose Open path or Save as path. Enter opens the selected dialog.",
            )
            .size(218. * u, 22. * u)
            .focusable(true)
            .active_descendant(if self.footer_save { SAVE } else { OPEN })
            .on_key(footer_key);
        for (save, x) in [(false, 0.), (true, 112.)] {
            let mut button = path_button(p, save).focusable(false);
            if save == self.footer_save {
                button = button.focus_ring_for(FOOTER, 2., 1., p.accent);
            }
            bar = bar.child(button.absolute(x * u, 0.));
        }
        bar
    }
}

fn footer_key(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = &event.mods;
    if mods.cmd || mods.ctrl || mods.logo || mods.alt || mods.shift {
        return false;
    }
    match event.key {
        Key::Left | Key::Right => {
            // With two actions, both directions wrap to the other one.
            s.project_path.footer_save = !s.project_path.footer_save;
            tx.instant();
        }
        Key::Enter => {
            if !tx.key_repeat() {
                let save = s.project_path.footer_save;
                begin_manual(s, tx, Action::project_file(save), false);
            }
        }
        _ => return false,
    }
    true
}

/// Welcome mounts Open alone and keeps its own keyboard stop.
pub(crate) fn path_button(p: &Palette, save: bool) -> El {
    let (key, label) = if save {
        (SAVE, "Save as path…")
    } else {
        (OPEN, "Open path…")
    };
    let button = p.control(key, label, 106., false, |_| {});
    let button = if save {
        button
    } else {
        button.help("Open an existing file or choose New project to create one by path.")
    };
    button
        .size(106. * p.scale, 22. * p.scale)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            s.project_path.footer_save = save;
            begin_manual(s, tx, Action::project_file(save), false);
        })
}

pub(super) fn continue_button(p: &Palette) -> El {
    p.control("save-path-continue", "Save as path…", 116., false, |_| {})
        .on_press(|s: &mut Studio, tx: &mut Tx| begin_manual(s, tx, Action::Save, true))
}

/// Mount last on both Welcome and Studio. Only one modal owns focus at a
/// time; its Escape must not also dismiss Welcome or the pending prompt.
pub(crate) fn project_overlay(s: &Studio, p: &Palette, w: f32, h: f32, tree: El) -> El {
    let Some(draft) = s.project_path.draft.as_ref() else {
        return if let Some(action) = &s.prompt {
            tree.on_key_preview(|s: &mut Studio, event, _| {
                event.key == Key::Escape && s.prompt.take().is_some()
            })
            .child(super::confirmation(s, action, p, w, h))
        } else {
            tree
        };
    };
    let id = draft.ticket.id;
    // At 200% the minimum Studio client area is 320 × 200 logical points.
    // Keep both action rows in view even for smaller embedded viewports.
    let fitted;
    let p = if w < 320. * p.scale || h < 200. * p.scale {
        let mut small = Palette::new(s.style, w, h, 1.);
        small.scale = (w / 320.).min(h / 200.).max(0.01);
        fitted = small;
        &fitted
    } else {
        p
    };
    let u = p.scale;
    let (title, hint, action) = match &draft.action {
        Action::Midi(request) if request.exporting() => (
            "Export MIDI",
            "Full local path to a new .mid or .midi file. Exports the full pattern without replacing existing files.",
            "Export",
        ),
        Action::Midi(_) => (
            "Import MIDI",
            "Full local path to a .mid or .midi file. Appends notes to the selected track at project tempo.",
            "Import",
        ),
        Action::Recovery => (
            "Find recovery",
            "Browse for the original .rizz or .rizz.json project or enter its full path. You can review the checkpoint before opening it.",
            "Find recovery",
        ),
        Action::Collect => (
            "Collect a copy",
            "Existing parent folder. Copy edits and media without saving the active project.",
            "Collect copy",
        ),
        Action::New(_) => (
            "New project",
            "Type a name or select the full path. Creates a new .rizz file in an existing folder. No overwrite.",
            "Create project",
        ),
        Action::Open(missing) => (
            if missing.is_some() {
                "Locate project"
            } else {
                "Open project"
            },
            "Full path to an existing .rizz or .rizz.json file.",
            "Open",
        ),
        Action::Save => (
            "Save project as",
            "New .rizz beside this project. No overwrite. File → Collect to folder path copies media elsewhere without switching projects.",
            if draft.ticket.pending.is_some() {
                "Save & continue"
            } else {
                "Save as"
            },
        ),
    };
    let width = (w - 24. * u).min(680. * u);
    let inner = width - 40. * u;
    // Reserve Copy's own row before the first press. A repeated press at
    // Save must never land on the newly offered confirmation action.
    let compact = width < 448. * u || h < 240. * u;
    let height = if compact { 192. } else { 232. } * u;
    let actions = if compact { 158. } else { 186. } * u;
    let tools = if compact { 26. } else { 12. } * u;
    let message = if draft.feedback_current() {
        draft.message.as_str()
    } else {
        ""
    };
    let dialog = el()
        .key(DIALOG)
        .role("dialog")
        .label(title)
        .modal_tx(false, move |s: &mut Studio, tx| cancel(s, tx, id))
        .size(width, height)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .child(
            p.label(title, if compact { 15. } else { 19. }, 700., p.accent)
                .absolute(20. * u, if compact { 3. } else { 16. } * u),
        )
        .child(
            p.label(
                if compact && !message.is_empty() {
                    ""
                } else {
                    hint
                },
                13.,
                500.,
                p.ink,
            )
            .w(inner)
            .max_lines(2)
            .help(hint)
            .absolute(20. * u, if compact { 94. } else { 46. } * u),
        )
        .child(
            text_input(&draft.edit, TextStyle::new(14. * u, 500.))
                .key(FIELD)
                .label(hint)
                .single_line()
                .size(inner, 34. * u)
                .padding(6. * u)
                .fill(p.bg)
                .color(p.ink)
                .border(1., p.accent)
                .autofocus()
                .on_edit_opt(move |s: &mut Studio| {
                    s.project_path
                        .draft
                        .as_mut()
                        .filter(|d| d.ticket.id == id)
                        .map(|d| &mut d.edit)
                })
                .on_submit(move |s: &mut Studio, tx| submit(s, tx, id))
                .absolute(20. * u, if compact { 58. } else { 84. } * u),
        )
        .child(
            p.label(message, 13., 550., p.accent)
                .key("project-path-message")
                .w(inner)
                .max_lines(if compact { 2 } else { 3 })
                .help(message.to_owned())
                .absolute(20. * u, if compact { 94. } else { 126. } * u),
        )
        .child(
            p.control("project-path-confirm", action, 138., true, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| submit(s, tx, id))
                .absolute(width - 262. * u, actions),
        )
        .child(
            p.control("project-path-cancel", "Cancel · Esc", 96., false, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| cancel(s, tx, id))
                .absolute(width - 116. * u, actions),
        );
    let dialog = if matches!(draft.action, Action::Save | Action::New(_)) {
        let dialog = dialog
            .child(
                p.control(
                    "project-path-select-name",
                    "Edit filename",
                    112.,
                    false,
                    |_| {},
                )
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| select_path(s, tx, id, true))
                .absolute(width - 252. * u, tools),
            )
            .child(
                p.control(
                    "project-path-select-all",
                    "Select full path",
                    112.,
                    false,
                    |_| {},
                )
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| select_path(s, tx, id, false))
                .absolute(width - 132. * u, tools),
            );
        if draft.confirm_copy && draft.feedback_current() {
            dialog.child(
                p.control(
                    "project-path-use-copy",
                    if draft.ticket.pending.is_some() {
                        "Use Copy & continue"
                    } else {
                        "Use Copy name"
                    },
                    154.,
                    false,
                    |_| {},
                )
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| use_copy(s, tx, id))
                .absolute(20. * u, if compact { 126. * u } else { actions }),
            )
        } else {
            dialog
        }
    } else if matches!(draft.action, Action::Open(None)) {
        dialog.child(
            p.control("project-new-path", "New project…", 112., false, |_| {})
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| new_instead(s, tx, id))
                .absolute(width - 132. * u, tools),
        )
    } else if matches!(draft.action, Action::Recovery) {
        dialog.child(
            p.control("recovery-browse", "Browse…", 96., false, |_| {})
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| browse_original(s, tx, id))
                .absolute(width - 116. * u, tools),
        )
    } else {
        dialog
    };
    tree.on_drop_files(|_: &mut Studio, _, _| {})
        .on_key_preview(move |s: &mut Studio, event: &KeyEvent, tx| {
            if event.key != Key::Escape {
                return false;
            }
            cancel(s, tx, id);
            true
        })
        .child(
            el().absolute(0., 0.)
                .size(w, h)
                .fill(p.bg.alpha(0.72))
                .child(dialog.absolute((w - width) * 0.5, ((h - height) * 0.5).max(0.))),
        )
}

#[cfg(test)]
mod save_as_tests {
    use super::*;
    use crate::{Controller, Score, session::save_dialog};
    use rune::{Env, Runtime};
    use std::fs;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mounted() -> anyhow::Result<(Scratch, Runtime<Studio>)> {
        let dir = Scratch(std::env::temp_dir().join(format!("save-as-{}", ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let source = Controller::create(&dir.0.join("Original.rizz"))?;
        let mut s = Studio::new(Score::load(&source, true)?);
        s.layout = Default::default();
        s.ui_zoom = 1.;
        s.paths.local = dir.0.join("profile");
        s.browser = crate::browser::State::new(&s.paths.local);
        let track = s.song.doc().tracks()[0].id();
        s.song.ctl.rename_track(track, "Unsaved take")?;
        let mut rt = Runtime::new(s, crate::view, (1280., 800.), Env::new(true, 1.));
        settle(&mut rt);
        Ok((dir, rt))
    }

    fn settle(rt: &mut Runtime<Studio>) {
        rt.frame(0.016);
        rt.frame(0.016);
    }

    fn enter(rt: &mut Runtime<Studio>) {
        assert_eq!(rt.presented_focus_key(), Some(FIELD));
        let event = KeyEvent::from(Key::Enter);
        rt.key(event.clone());
        rt.key_up(event);
        settle(rt);
    }

    fn input(rt: &Runtime<Studio>) -> &str {
        &rt.state.project_path.draft.as_ref().unwrap().edit.text
    }

    fn text(rt: &Runtime<Studio>, key: &str) -> String {
        rt.elements()
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text.clone())
            .unwrap_or_default()
    }

    #[test]
    fn untouched_copy_requires_explicit_confirmation_even_before_close() -> anyhow::Result<()> {
        let (_dir, mut rt) = mounted()?;
        let source = rt.state.song.ctl.source().to_owned();
        let original = fs::read(&source)?;
        rt.update(|s, tx| s.request(Transition::Close, tx));
        settle(&mut rt);
        rt.click("save-path-continue");
        settle(&mut rt);
        let suggested = PathBuf::from(input(&rt));
        assert!(input(&rt).ends_with(" - Copy.rizz"));
        for button in [true, false] {
            if button {
                rt.click("project-path-confirm");
                settle(&mut rt);
            } else {
                enter(&mut rt);
            }
            assert!(!suggested.exists() && rt.state.dirty() && !rt.state.allow_close);
            assert!(matches!(rt.state.prompt, Some(Transition::Close)));
            assert_eq!(Path::new(input(&rt)), suggested);
            assert!(text(&rt, "project-path-message").contains("Copy"));
            assert_eq!(rt.state.song.ctl.source(), source);
        }
        rt.click("project-path-use-copy");
        settle(&mut rt);
        assert!(rt.state.allow_close && rt.state.prompt.is_none());
        assert_eq!(fs::read(source)?, original);
        let saved = Controller::open_preserving(&suggested, true)?;
        assert_eq!(saved.project().tracks()[0].name(), "Unsaved take");
        Ok(())
    }

    #[test]
    fn compact_save_repeat_click_is_not_copy_consent() -> anyhow::Result<()> {
        for (w, h) in [(400., 300.), (320., 200.), (640., 400.)] {
            let (_dir, mut rt) = mounted()?;
            rt.update(|s, tx| s.request(Transition::Close, tx));
            settle(&mut rt);
            rt.click("save-path-continue");
            rt.set_viewport((w, h), 1.);
            rt.settle_all();
            settle(&mut rt);
            let suggested = PathBuf::from(input(&rt));
            let (x, y) = rt.find("project-path-confirm").unwrap();
            assert!(x < w && y < h, "Save must fit {w}x{h}");
            for _ in 0..2 {
                rt.pointer_down(x, y);
                rt.frame(0.016);
                rt.pointer_up(x, y);
                rt.settle_all();
                settle(&mut rt);
                assert!(!suggested.exists() && !rt.state.allow_close && rt.state.dirty());
            }
            let [a, b, c, d] = rt.presented("project-path-use-copy").unwrap().0;
            let [left, top, width, height] = rt.presented("project-path-confirm").unwrap().0;
            assert!(a >= 0. && b >= 0. && a + c <= w && b + d <= h);
            assert!(a + c <= left || left + width <= a || b + d <= top || top + height <= b);
            rt.click("project-path-use-copy");
            settle(&mut rt);
            assert!(suggested.exists() && rt.state.allow_close);
        }
        Ok(())
    }

    #[test]
    fn extensionless_copy_still_needs_confirmation_and_a_current_ticket() -> anyhow::Result<()> {
        let (_dir, mut rt) = mounted()?;
        let source = rt.state.song.ctl.source().to_owned();
        rt.click(SAVE);
        settle(&mut rt);
        let copy = PathBuf::from(input(&rt));
        let without_extension = copy.with_extension("");
        rt.click("project-path-select-all");
        settle(&mut rt);
        rt.paste(without_extension.to_str().unwrap());
        settle(&mut rt);
        enter(&mut rt);
        assert!(!copy.exists() && rt.state.dirty());
        assert_eq!(Path::new(input(&rt)), without_extension);
        rt.click("project-path-confirm");
        settle(&mut rt);
        assert!(rt.find("project-path-use-copy").is_some());
        assert!(!copy.exists());

        // An edit in another window invalidates even an explicit approval.
        rt.state.song.ctl.set_tempo(143.)?;
        assert!(rt.state.song.ctl.undo()?);
        rt.click("project-path-use-copy");
        settle(&mut rt);
        assert!(rt.state.notice.contains("retry Save"));
        assert!(!copy.exists() && rt.state.dirty() && !rt.state.project_path.active());
        assert_eq!(rt.state.song.ctl.source(), source);
        Ok(())
    }

    #[test]
    fn replace_path_then_retry_with_only_the_filename_and_show_file_identity() -> anyhow::Result<()>
    {
        let (_dir, mut rt) = mounted()?;
        let source = rt.state.song.ctl.source().to_owned();
        let id = rt.state.song.doc().meta().id;
        let taken = source.with_file_name("Taken 曲.rizz");
        fs::write(&taken, b"keep")?;
        let folder = source.with_file_name("Elsewhere");
        fs::create_dir(&folder)?;
        rt.click(SAVE);
        settle(&mut rt);
        let copy = PathBuf::from(input(&rt));
        enter(&mut rt);
        assert!(!copy.exists());
        for (bad, reason) in [
            (PathBuf::from("relative.rizz"), "full local"),
            (source.with_file_name("Mix.wav"), ".rizz"),
            (folder.join("Mix.rizz"), "Collect"),
            (taken.clone(), "already exists"),
        ] {
            rt.click("project-path-select-all");
            settle(&mut rt);
            rt.paste(bad.to_str().unwrap());
            settle(&mut rt);
            assert_eq!(input(&rt), bad.to_str().unwrap());
            assert!(rt.find("project-path-use-copy").is_none());
            enter(&mut rt);
            assert_eq!(input(&rt), bad.to_str().unwrap());
            assert_eq!(rt.presented_focus_key(), Some(FIELD));
            let message = text(&rt, "project-path-message");
            assert!(message.contains(reason), "{message}");
            assert!(rt.state.dirty());
            assert_eq!(rt.state.song.ctl.source(), source);
        }
        assert_eq!(fs::read(&taken)?.as_slice(), b"keep");
        assert_eq!(fs::read_dir(folder)?.count(), 0);
        rt.click("project-path-select-name");
        settle(&mut rt);
        rt.key(KeyEvent::from(Key::Text("Mix 夜".into())));
        settle(&mut rt);
        assert_eq!(Path::new(input(&rt)), source.with_file_name("Mix 夜"));
        rt.click("project-path-confirm");
        settle(&mut rt);
        let saved = source.with_file_name("Mix 夜.rizz");
        assert_eq!(rt.state.song.ctl.source(), saved);
        assert!(!rt.state.dirty() && !copy.exists());
        assert_eq!(rt.state.song.doc().meta().id, id);
        assert_eq!(rt.state.song.doc().meta().title, "Original");
        assert_eq!(text(&rt, "transport-project-file"), "Mix 夜.rizz");
        assert!(text(&rt, "transport-project-title").contains("Original"));

        // Temp paths deliberately don't enter history. Mount both siblings
        // with genuine metadata, as after a cold Welcome peek.
        let mut welcome = crate::welcome::State::default();
        rt.state.layout.recents.entries.clear();
        for path in [saved, source] {
            welcome.queue(path.clone());
            assert!(welcome.tick());
            rt.state
                .layout
                .recents
                .entries
                .push(crate::recents::RecentEntry {
                    path,
                    pinned: false,
                    last_used_utc: String::new(),
                });
        }
        rt.state.welcome = Some(welcome);
        rt.update(|_, tx| tx.instant());
        settle(&mut rt);
        for (i, filename) in ["Mix 夜.rizz", "Original.rizz"].iter().enumerate() {
            let name = text(&rt, &format!("welcome-recent-name-{i}"));
            assert!(name.trim().starts_with(*filename), "{name}");
        }
        assert!(text(&rt, "welcome-recent-details-0").contains("Title: Original"));
        Ok(())
    }

    #[test]
    fn native_retry_keeps_the_rejected_name_beside_the_source() -> anyhow::Result<()> {
        let (_dir, mut rt) = mounted()?;
        let source = rt.state.song.ctl.source().to_owned();
        let folder = source.with_file_name("Elsewhere");
        fs::create_dir(&folder)?;
        let chosen = folder.join("Mix 夜.rizz");
        rt.update(|s, tx| save_dialog(s, tx, false));
        settle(&mut rt);
        rt.resolve_file_dialog(Some(chosen.clone())).unwrap();
        settle(&mut rt);
        assert!(!chosen.exists() && rt.state.dirty());
        assert!(rt.state.notice.contains("Collect"));
        rt.update(|s, tx| save_dialog(s, tx, false));
        settle(&mut rt);
        let (_, options) = rt.file_dialog().unwrap();
        assert_eq!(options.directory.as_deref(), source.parent());
        assert_eq!(options.file_name.as_deref(), Some("Mix 夜.rizz"));
        Ok(())
    }

    #[test]
    fn failed_native_retry_carries_only_the_leaf_into_manual_entry() -> anyhow::Result<()> {
        let (_dir, mut rt) = mounted()?;
        let source = rt.state.song.ctl.source().to_owned();
        let sibling = source.with_file_name("Retake 夜.rizz");
        let rejected = source.with_file_name("Missing").join("Retake 夜.rizz");
        rt.update(|s, tx| save_dialog(s, tx, false));
        settle(&mut rt);
        rt.resolve_file_dialog(Some(rejected.clone())).unwrap();
        settle(&mut rt);
        assert!(rt.state.notice.contains("Collect"));

        // A second request with a chooser outstanding produces a real Err.
        rt.update(crate::session::open);
        settle(&mut rt);
        rt.update(|s, tx| save_dialog(s, tx, false));
        settle(&mut rt);
        assert_eq!(Path::new(input(&rt)), sibling);
        rt.resolve_file_dialog(None).unwrap();
        settle(&mut rt);
        assert!(rt.state.dirty() && !sibling.exists());
        enter(&mut rt);
        assert_eq!(rt.state.song.ctl.source(), sibling);
        assert!(!rejected.exists() && !rt.state.dirty());
        Ok(())
    }
}
