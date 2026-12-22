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
    chooser: Option<ProjectId>,
    draft: Option<Draft>,
    footer_save: bool,
}

impl PathState {
    pub(crate) fn active(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn invalidate(&mut self) {
        self.chooser = None;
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

    pub(super) fn current(&self, s: &mut Studio, save: bool) -> bool {
        self.current_for(s, &Action::project_file(save))
    }

    fn current_for(&self, s: &mut Studio, action: &Action) -> bool {
        if self.revision != s.song.ctl.document_revision() || self.source != s.song.ctl.source() {
            s.notice = match action {
                Action::Open(_) => "Project changed while choosing a file · retry Open",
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
}

const FIELD: &str = "project-path";

pub(super) fn fallback(s: &mut Studio, tx: &mut Tx, ticket: Ticket, action: Action, error: String) {
    if !ticket.current_for(s, &action) {
        return;
    }
    let suggested = match &action {
        Action::Open(missing) => missing.clone(),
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
    // Never propose a lossy spelling of a native path.
    let text = suggested
        .as_deref()
        .and_then(Path::to_str)
        .filter(|s| !s.contains(['\n', '\r']))
        .unwrap_or_default();
    let mut edit = TextEdit::new(text);
    edit.set_selection(0, text.len());
    let message = if error.is_empty() {
        error
    } else {
        format!("File chooser unavailable. Enter the path below. {error}")
    };
    s.project_path.draft = Some(Draft {
        ticket,
        action,
        edit,
        message,
    });
    tx.focus(FIELD, false);
    tx.instant();
}

fn begin_manual(s: &mut Studio, tx: &mut Tx, action: Action, continuing: bool) {
    if s.project_path.active() || s.prompt.is_some() != continuing {
        return;
    }
    crate::link::before_chooser(s);
    let ticket = Ticket::begin(s);
    s.project_path.invalidate();
    fallback(s, tx, ticket, action, String::new());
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
        crate::link::before_chooser(self);
        let ticket = Ticket::begin(self);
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
        if s.prompt.is_some() {
            tx.focus("save-and-continue", true);
        } else if matches!(draft.action, Action::Recovery) {
            tx.focus("welcome-find-recovery", true);
        } else if s.welcome.is_some() {
            tx.focus("welcome-open", true);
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
        Action::Save => {}
    }
    if path.is_dir() {
        return Err("Enter a new filename inside the folder.");
    }
    let path = chosen_project_path(path).ok_or("Enter a project name before .rizz.")?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rizz"))
    {
        return Err("Use a new .rizz filename.");
    }
    Ok(path)
}

fn submit(s: &mut Studio, tx: &mut Tx, id: ProjectId) {
    submit_path(s, tx, id, None);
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
    let path = match (&draft.action, chosen) {
        (Action::Recovery, Some(path)) => Ok(path),
        _ => checked_path(&draft.edit.text, &draft.action),
    };
    match path {
        Err(reason) => draft.message = reason.into(),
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
    s.project_path.draft = Some(draft);
    tx.focus(FIELD, false);
}

const FOOTER: &str = "project-path-actions";
const OPEN: &str = "project-open-path";
const SAVE: &str = "project-save-path";

impl PathState {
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
    p.control(key, label, 106., false, |_| {})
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
        return if s.prompt.is_some() {
            tree.on_key_preview(|s: &mut Studio, event, _| {
                event.key == Key::Escape && s.prompt.take().is_some()
            })
            .child(super::confirmation(p, w, h))
        } else {
            tree
        };
    };
    let id = draft.ticket.id;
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
            "Collect project and media",
            "Full path to an existing parent folder. A new subfolder will hold the copy, including unsaved edits.",
            "Collect",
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
            "New .rizz file beside this project. Existing files are never replaced.",
            if draft.ticket.pending.is_some() {
                "Save & continue"
            } else {
                "Save as"
            },
        ),
    };
    let width = (w - 24. * u).min(680. * u);
    let inner = width - 40. * u;
    let dialog = el()
        .key("project-path-dialog")
        .role("dialog")
        .label(title)
        .modal_tx(false, move |s: &mut Studio, tx| cancel(s, tx, id))
        .size(width, 232. * u)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .child(
            p.label(title, 19., 700., p.accent)
                .absolute(20. * u, 16. * u),
        )
        .child(
            p.label(hint, 13., 500., p.ink)
                .w(inner)
                .max_lines(2)
                .absolute(20. * u, 46. * u),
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
                .absolute(20. * u, 84. * u),
        )
        .child(
            p.label(&draft.message, 13., 550., p.accent)
                .key("project-path-message")
                .w(inner)
                .max_lines(3)
                .help(draft.message.clone())
                .absolute(20. * u, 126. * u),
        )
        .child(
            p.control("project-path-confirm", action, 138., true, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| submit(s, tx, id))
                .absolute(width - 262. * u, 186. * u),
        )
        .child(
            p.control("project-path-cancel", "Cancel · Esc", 96., false, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| cancel(s, tx, id))
                .absolute(width - 116. * u, 186. * u),
        );
    let dialog = if matches!(draft.action, Action::Recovery) {
        dialog.child(
            p.control("recovery-browse", "Browse…", 96., false, |_| {})
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| browse_original(s, tx, id))
                .absolute(width - 116. * u, 12. * u),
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
                .child(dialog.absolute((w - width) * 0.5, ((h - 232. * u) * 0.5).max(0.))),
        )
}
