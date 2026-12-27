//! A session binding for the shared editor. A view change may hide a draft,
//! but it can never retarget it or submit it to a different document.
use super::{
    Studio, controls,
    dock::{self, Dock, Gesture},
    fx, matrix, matrix_inspect, surface,
};
use rizz_core::{Document, TrackId};
use rizz_dsp::forge::presets;
use rizz_vm::forge::{Draft, Mapping, Preset, Target, WOBBLE_RATES};
use rizzdaw_rune::controller::forge::ForgeEdit;
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, col, el, row, spacer, text};
use std::path::PathBuf;
use std::sync::{Arc, Weak};

#[path = "changes.rs"]
mod changes;
#[path = "comparison.rs"]
mod comparison;
#[path = "explore.rs"]
pub(super) mod explore;
#[path = "expressive.rs"]
mod expressive;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Sound,
    Matrix,
    Perform,
}

impl Page {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Sound => "forge-tab-Sound",
            Self::Matrix => "forge-tab-Matrix",
            Self::Perform => "forge-tab-Perform",
        }
    }
}

fn choose_page(s: &mut Studio, target: Target, page: Page, tx: &mut rune::Tx) {
    if let Some(e) = &mut s.forge.editor
        && e.draft.target() == target
    {
        if e.page == Page::Sound && page == Page::Matrix {
            let group = s.forge.controls.group;
            if let Some(n) = super::adsr::envelope_number(group) {
                e.route_source = Some(format!("env{n}"));
            } else if let Some(n) = super::lfosection::lfo_number(group) {
                e.route_source = Some(format!("lfo{n}"));
            }
        }
        e.page = page;
        dock::focus(s, tx, page.key());
        if page == Page::Matrix {
            tx.scroll_into_view("forge-routing");
        }
    }
}

pub(super) struct Editor {
    pub(super) keybed: super::keybed::State,
    pub(super) preset_save: super::preset_save::State,
    pub(super) draft: Draft,
    original: Weak<Document>,
    // The VM target identifies the open control session. Its document binding
    // can advance only across a verified Pattern or Matrix commit.
    source_revision: u64,
    // The text itself uses Forge's normal control-entry buffer. Keep the
    // original strip projection for the lifetime of that interaction only.
    #[cfg(feature = "workspace-experimental")]
    pub(super) depth_entry:
        Option<Arc<crate::workspace_ui::automation_strip::AutomationStripModel>>,
    path: PathBuf,
    pub(super) page: Page,
    // Browsing sources never adds a route or changes the patch revision.
    route_source: Option<String>,
    mappings: Vec<Mapping>,
    pub(super) submitted: bool,
    from_browser: bool,
    pub(super) pedal_entry: bool,
    pub(super) viz: super::viz::Cache,
    /// Gesture scratch for envelope direct manipulation: the physical values
    /// at pointer-down, so drags apply travel-relative changes and cancel can
    /// restore them. One drag is live at a time.
    pub(super) viz_grab: [f32; 2],
    /// Speculative draft renders on an independent output stream. Dropping
    /// the editor stops playback and the worker with it.
    pub(super) audition: super::audition::Audition,
    /// Loaded-patch inspection: explicit compare/restore actions over the
    /// shared machine. Session-local like the draft itself.
    pub(super) compare: rizz_vm::forge::compare::DraftCompare,
    comparison: comparison::Session,
    pub(super) explore: explore::State,
    changes: changes::Navigation,
    examples: expressive::State,
}

fn preset(name: &str) -> Result<Preset, String> {
    // Canonical factory expansion lives in the shared layer: patch and the
    // four performance mappings arrive together, never diverging.
    Preset::from_factory(presets::find(name).ok_or_else(|| {
        format!("Unknown Forge preset {name:?}. Draft unchanged. Choose another browser sound.")
    })?)
}

fn bound(s: &Studio, target: Target) -> bool {
    let Some(track) = s.song.doc().track(target.track) else {
        return false;
    };
    s.song.ctl.document_revision() == target.revision
        && !rizz_engine::freeze::is_frozen(track)
        && track
            .native_instrument()
            .is_some_and(|slot| slot.enabled && slot.id == target.slot)
}

impl Editor {
    pub(super) fn dirty(&self) -> bool {
        self.draft.dirty() || self.submitted
    }

    pub(super) fn current(&self, s: &Studio) -> bool {
        self.original.as_ptr() == Arc::as_ptr(s.song.doc())
            && self.path == s.song.ctl.source()
            && bound(
                s,
                Target {
                    revision: self.source_revision,
                    ..self.draft.target()
                },
            )
    }

    pub(super) fn title(&self, s: &Studio) -> String {
        let track = s.song.doc().track(self.draft.target().track);
        let name = track.map_or("Removed track", |t| t.name());
        // An uncommitted selection belongs to the draft, not the track.
        let sound = if self.draft.patch().get("preset").is_none() && self.current(s) {
            track.and_then(|t| super::model::instrument_name(t))
        } else {
            None
        };
        let instrument = sound.as_deref().unwrap_or_else(|| self.draft.name());
        format!("Instrument: {instrument}    /    Track: {name}")
    }

    pub(super) fn writable(&self, s: &Studio, target: Target) -> bool {
        self.draft.target() == target
            && self.current(s)
            && !self.submitted
            && s.forge.replace.is_none()
            && !s.lost
            && !s.song.ctl.forge_edit_active()
    }
}

pub(super) fn open_from_pedal(s: &mut Studio, target: Target) {
    open(s, target, None);
    if let Some(editor) = s.forge.editor.as_mut() {
        editor.pedal_entry = true;
    }
}

pub(super) fn open(s: &mut Studio, target: Target, cutoff: Option<f32>) {
    if s.forge.editor.is_some() || s.lost || s.song.ctl.forge_edit_active() || !bound(s, target) {
        s.notice = "Select an enabled, editable Forge instrument".into();
        return;
    }
    s.forge.playable = false;
    let Some(slot) = s
        .song
        .doc()
        .track(target.track)
        .and_then(|t| t.native_instrument())
    else {
        return;
    };
    let slot_id = slot.id;
    let patch_json = slot.patch_json.clone();
    let result = serde_json::from_str(&patch_json)
        .map_err(|e| e.to_string())
        .and_then(|patch| Draft::new(target, patch));
    let draft = match result {
        Ok(draft) => draft,
        Err(message) => {
            s.notice = message;
            return;
        }
    };
    s.forge.controls = Default::default();
    s.forge.dock_cursor = None;
    s.forge.editor = Some(Editor {
        keybed: Default::default(),
        preset_save: Default::default(),
        mappings: presets::find(draft.name())
            .and_then(|p| Preset::from_factory(p).ok())
            .map(|p| p.mappings)
            .unwrap_or_default(),
        draft,
        original: Arc::downgrade(s.song.doc()),
        source_revision: target.revision,
        #[cfg(feature = "workspace-experimental")]
        depth_entry: None,
        path: s.song.ctl.source().to_owned(),
        page: Page::Sound,
        route_source: None,
        submitted: false,
        from_browser: false,
        pedal_entry: false,
        viz: Default::default(),
        viz_grab: [0.; 2],
        audition: super::audition::Audition::new(s.song.doc(), target.track, slot_id, patch_json),
        compare: Default::default(),
        comparison: Default::default(),
        explore: Default::default(),
        changes: Default::default(),
        examples: Default::default(),
    });
    if let Some(value) = cutoff {
        edit(s, target, |d| {
            d.set("filter1.cutoff", serde_json::json!(value))
        });
    }
}

pub(super) fn edit(
    s: &mut Studio,
    target: Target,
    change: impl FnOnce(&mut Draft) -> Result<(), String>,
) {
    if !s
        .forge
        .editor
        .as_ref()
        .is_some_and(|e| e.writable(s, target))
    {
        s.notice = "Forge draft is busy or its source changed".into();
        return;
    }
    if let Some(e) = &mut s.forge.editor {
        s.notice = change(&mut e.draft).err().unwrap_or_default();
        s.pending = 6;
    }
}

/// A synchronous Pattern take or Matrix lane edit can change the track while
/// the patch stays open.
/// Never use patch equality alone to revive an already stale editor.
pub(crate) struct PatternBinding {
    before: Arc<Document>,
    target: Target,
    revision: u64,
}

#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
pub(crate) fn prepare_pattern(s: &Studio) -> Result<Option<PatternBinding>, &'static str> {
    prepare_binding(s)
}

pub(super) fn prepare_binding(s: &Studio) -> Result<Option<PatternBinding>, &'static str> {
    if s.song.ctl.forge_edit_active() {
        return Err("Wait for the Forge print to finish, then commit the pattern.");
    }
    let Some(e) = &s.forge.editor else {
        return Ok(None);
    };
    if super::control_edit_active(s) || s.forge.replace.is_some() || s.forge.picker.is_some() {
        return Err("Finish the Forge control or preset edit, then commit the pattern.");
    }
    let target = e.draft.target();
    if !e.writable(s, target) {
        // A stale clean editor has no local changes to lose. Leave its
        // existing conflict intact without blocking work on another track.
        return if e.dirty() {
            Err("Forge source changed · review the unsaved patch in Forge before cancelling it.")
        } else {
            Ok(None)
        };
    }
    let loaded = s
        .song
        .doc()
        .track(target.track)
        .and_then(|track| track.native_instrument())
        .and_then(|slot| serde_json::from_str::<serde_json::Value>(&slot.patch_json).ok());
    if loaded.as_ref() != Some(e.draft.original()) {
        return Err(
            "Forge patch changed · review the draft in Forge before committing the pattern.",
        );
    }
    Ok(Some(PatternBinding {
        before: s.song.doc().clone(),
        target,
        revision: e.source_revision,
    }))
}

impl PatternBinding {
    /// Called only after the command accepted its exact document and revision.
    /// Keep the VM draft (including preset, routing, Grit and compare state)
    /// untouched. A different document transition must still invalidate it.
    pub(crate) fn finish(self, s: &mut Studio) -> bool {
        let revision = s.song.ctl.document_revision();
        if self.revision.checked_add(1) != Some(revision)
            || !bound(
                s,
                Target {
                    revision,
                    ..self.target
                },
            )
        {
            return false;
        }
        let doc = s.song.doc();
        let (Some(before), Some(after), Some(editor)) = (
            self.before.track(self.target.track),
            doc.track(self.target.track),
            &mut s.forge.editor,
        ) else {
            return false;
        };
        let Some(slot) = after.native_instrument() else {
            return false;
        };
        if editor.original.as_ptr() != Arc::as_ptr(&self.before)
            || editor.source_revision != self.revision
            || editor.path != s.song.ctl.source()
            || editor.draft.target() != self.target
            || before.native_instrument() != Some(slot)
        {
            return false;
        }
        if !Arc::ptr_eq(before, after) {
            // Audition workers cache their document's extracted MIDI score.
            // Drop the old queue and retain the musician's audition setting.
            let enabled = editor.audition.enabled();
            editor.audition = super::audition::Audition::new(
                doc,
                self.target.track,
                slot.id,
                slot.patch_json.clone(),
            );
            if !enabled {
                editor.audition.set_enabled(false);
            }
        }
        editor.original = Arc::downgrade(doc);
        editor.source_revision = revision;
        true
    }
}

/// An armed replacement confirmation: the browser preset choice that would
/// discard the dirty custom draft, remembered with the keyboard focus the
/// dialog interrupted so cancel can restore it.
pub(crate) struct Replace {
    target: Target,
    edit_revision: u64,
    pub(crate) preset: String,
    pub(crate) focus: Option<String>,
    /// Distinguishes "captured nothing" from "not yet captured": a rebuild
    /// remount must never re-read the dialog's own trapped focus.
    pub(crate) captured: bool,
}

/// Select the preset into the open session: an ordinary draft edit plus the
/// browser-session presentation flags. Shared by the clean fast path and the
/// confirmed replacement, so both agree exactly on what selection means.
fn select_into_session(s: &mut Studio, target: Target, name: &str) -> bool {
    edit(s, target, |d| d.select(&preset(name)?));
    if !s.notice.is_empty() {
        return false;
    }
    if let Some(e) = &mut s.forge.editor {
        e.from_browser = true;
        e.pedal_entry = false;
        e.examples = Default::default();
        e.page = Page::Sound;
        e.route_source = None;
        s.forge.controls = Default::default();
        s.forge.dock_cursor = None;
        crate::browser::stop_preview(s);
        super::reveal(s);
    }
    true
}

/// A browser drop must not overwrite an unfinished edit, even on another lane.
/// With a dirty custom draft on the very track the preset targets, the drop
/// neither discards nor flatly refuses: it arms the replacement confirmation
/// and the musician decides. A clean draft still selects straight into the
/// session; other lanes and in-flight prints keep the outright refusal because
/// no confirmation could honor them.
pub(crate) fn select_for_editor(s: &mut Studio, track: TrackId, name: &str) -> bool {
    let Some(editor) = &s.forge.editor else {
        return false;
    };
    let target = editor.draft.target();
    if target.track != track || editor.submitted {
        s.notice = "Apply or cancel the open Forge patch before choosing another preset".into();
    } else if super::control_edit_active(s) {
        s.notice = "Finish or cancel the Forge control edit before choosing another preset".into();
    } else if editor.draft.dirty() {
        let edit_revision = editor.draft.edit_revision();
        crate::typing::cancel(s);
        // Re-arming while a dialog is already open keeps the original focus
        // capture: the interruption the cancel must undo is the first one,
        // whichever preset choice ends up confirmed.
        let (focus, captured) = s
            .forge
            .replace
            .take()
            .map_or((None, false), |armed| (armed.focus, armed.captured));
        s.forge.replace = Some(Replace {
            target,
            edit_revision,
            preset: name.to_owned(),
            focus,
            captured,
        });
        s.notice = String::new();
    } else {
        select_into_session(s, target, name);
    }
    true
}

/// The confirmed replacement re-validates the session it targets — prints,
/// undo and document edits can land while the dialog is open — and only then
/// discards the custom draft for the chosen preset.
pub(crate) fn confirm_replace(s: &mut Studio, tx: &mut rune::Tx) {
    let Some(replace) = s.forge.replace.take() else {
        return;
    };
    let valid = !super::control_edit_active(s)
        && s.forge.editor.as_ref().is_some_and(|e| {
            e.writable(s, replace.target) && e.draft.edit_revision() == replace.edit_revision
        });
    if !valid {
        s.notice = "The Forge editor session changed before the replacement".into();
    }
    if valid && select_into_session(s, replace.target, &replace.preset) {
        let key = if s.forge.playable {
            "forge-play-filter1.cutoff"
        } else {
            Page::Sound.key()
        };
        dock::focus(s, tx, key);
    } else if let Some(focus) = replace.focus {
        tx.focus(focus, false);
    }
    tx.instant();
}

/// Cancelling the replacement leaves the custom draft exactly as it was and
/// returns keyboard focus to the element the dialog interrupted. Pointer
/// openings capture no focus, and restoring nothing matches the pre-dialog
/// state just as well.
pub(crate) fn cancel_replace(s: &mut Studio, tx: &mut rune::Tx) {
    if let Some(replace) = s.forge.replace.take()
        && let Some(focus) = replace.focus
    {
        tx.focus(focus, false);
    }
    tx.instant();
}

/// The replacement confirmation modal. Outside-click and Escape dismiss to
/// cancel — the non-destructive direction — and focus is captured as the
/// dialog mounts, before its autofocus lands, so cancel can restore exactly
/// what the dialog interrupted.
pub(crate) fn replace_view(s: &Studio, p: &crate::Palette, w: f32, h: f32) -> El {
    use rizzdaw_rune::design::{tooltip, tooltip_keys};
    let Some(replace) = s.forge.replace.as_ref() else {
        return el();
    };
    let u = p.scale;
    let dialog = el()
        .key("forge-replace-dialog")
        .role("dialog")
        .label("Replace Forge draft")
        .modal_tx(true, |s: &mut Studio, tx: &mut rune::Tx| {
            cancel_replace(s, tx)
        })
        .on_mount(|s: &mut Studio, tx: &mut rune::Tx| {
            let captured = tx.focused().map(str::to_owned);
            if let Some(replace) = s.forge.replace.as_mut()
                && !replace.captured
            {
                // Capture once per arm: a rebuild remount would otherwise read
                // the dialog's own trapped focus and destroy the restore target.
                replace.focus = captured;
                replace.captured = true;
            }
        })
        .size(465. * u, 145. * u)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .child(
            p.label("Replace the open Forge draft?", 19., 700., p.accent)
                .absolute(22. * u, 18. * u),
        )
        .child(
            p.label(
                format!(
                    "{} will replace the draft. Your custom edits will be discarded.",
                    replace.preset
                ),
                13.,
                500.,
                p.dim,
            )
            .key("forge-replace-message")
            .size(420. * u, 30. * u)
            .absolute(22. * u, 52. * u),
        )
        .child(
            tooltip_keys(
                p.control_tx("forge-replace-cancel", "Cancel", 96., true, |s, tx| {
                    cancel_replace(s, tx)
                })
                .autofocus(),
                "Keep the custom edits and return to what you were doing",
                ["Esc"],
            )
            .absolute(238. * u, 96. * u),
        )
        .child(
            tooltip(
                p.control_tx("forge-replace-confirm", "Replace", 96., false, |s, tx| {
                    confirm_replace(s, tx)
                }),
                "Discard the custom edits and load this preset",
            )
            .absolute(346. * u, 96. * u),
        );
    el().absolute(0., 0.)
        .size(w, h)
        .center()
        .fill(p.bg.alpha(0.72))
        .child(dialog)
}

/// Explicit compare entry: read-only inspection of the loaded patch. The
/// draft is never touched — the shared machine only flips the session phase
/// and focus lands on restore, the first control of the compare surface.
pub(super) fn compare_begin(s: &mut Studio, target: Target, tx: &mut rune::Tx) {
    let keyboard = super::keybed::eligible(s);
    let mut entered = false;
    if let Some(e) = s
        .forge
        .editor
        .as_mut()
        .filter(|e| !e.submitted && e.draft.target() == target)
    {
        match e.compare.begin(&e.draft) {
            Ok(true) => entered = true,
            Ok(false) => {}
            Err(error) => s.notice = error,
        }
    }
    if entered {
        if keyboard {
            crate::typing::cancel(s);
        }
        dock::focus(s, tx, "forge-compare-restore");
    }
    tx.instant();
}

/// Explicit restore: exit inspection only. Edits are never cancelled and the
/// patch memory never moves; focus returns to the compare entry in the bar.
pub(super) fn compare_restore(s: &mut Studio, target: Target, tx: &mut rune::Tx) {
    let mut exited = false;
    if let Some(e) = s
        .forge
        .editor
        .as_mut()
        .filter(|e| e.draft.target() == target)
    {
        match e.compare.restore(&e.draft) {
            Ok(true) => exited = true,
            Ok(false) => {}
            Err(error) => s.notice = error,
        }
    }
    if exited {
        dock::focus(s, tx, "forge-compare");
    }
    tx.instant();
}

/// The read-only inspection surface: restore first, then the canonical diff
/// — status, up to eight scalar rows with exact choice labels and units,
/// structural route and rate-pattern counts, and the preset identity. The
/// draft behind it is live and unchanged; any newer edit ends the inspection
/// through the session sync rather than through locks on this surface.
fn compare_surface(
    view: &rizz_vm::forge::compare::DraftCompareView,
    editor: &Editor,
    t: Tokens,
    w: f32,
    h: f32,
    dock: &Dock,
) -> El {
    let restore = fx::button(
        t,
        "forge-compare-restore",
        &view.restore_label,
        96.,
        true,
        true,
        |_| {},
    )
    .help("Exit the loaded-patch inspection and return to the editable draft. No edits are lost.");
    let restore = comparison::bind(editor, dock, restore, true);
    let preview = explore::status(editor);
    let mut rows = col().gap(3.).child(
        row().center_y().gap(8.).child(restore).child(
            text(preview.clone().unwrap_or_else(|| view.status_text.clone()))
                .font(LABEL)
                .color(t.accent)
                .max_lines(1)
                .key("forge-compare-status"),
        ),
    );
    rows = rows.child(explore::view(editor, t, dock));
    for change in &view.changes {
        rows = rows.child(
            text(format!(
                "{}: loaded {} · draft {}",
                change.key, change.loaded, change.draft
            ))
            .font(CAPTION)
            .color(t.text)
            .max_lines(1)
            .key(format!("forge-compare-row-{}", change.key)),
        );
    }
    if view.omitted_change_count > 0 {
        rows = rows.child(
            text(format!(
                "… and {} more scalar changes",
                view.omitted_change_count
            ))
            .font(CAPTION)
            .color(t.secondary)
            .max_lines(1)
            .key("forge-compare-omitted"),
        );
    }
    if view.route_change_count > 0 {
        for (slot, detail) in changes::route_differences(&editor.draft) {
            rows = rows.child(
                text(detail.clone())
                    .key(format!("forge-compare-route-{slot}"))
                    .font(CAPTION)
                    .color(t.text)
                    .w(w - 12.)
                    .truncate_fade()
                    .label(detail.clone())
                    .help(format!("{detail}. Stored route depths only. Use Next change to inspect occupied draft slots; Restore route keeps manual overrides.")),
            );
        }
    }
    col()
        .key("forge-compare-surface")
        .role("group")
        .label(preview.unwrap_or_else(|| view.accessibility_text.clone()))
        .size(w, h)
        .padding(6.)
        .gap(4.)
        .child(rows)
}

pub(super) fn apply(s: &mut Studio, target: Target) {
    let Some(e) = s.forge.editor.as_ref().filter(|e| e.writable(s, target)) else {
        return;
    };
    let Some(mut request) = e.draft.request() else {
        return;
    };
    e.examples.prepare_apply(&mut request);
    // Publish against the checked snapshot, never the latest revision by
    // default. Keep the VM's replacement, Grit and deletion intents intact.
    request.target.revision = e.source_revision;
    let original = e.original.clone();
    let path = e.path.clone();
    if s.forge.playable || super::keybed::eligible(s) {
        crate::typing::cancel(s);
    }
    let revision = s.song.ctl.document_revision();
    s.run(move |ctl| {
        // run() may have cancelled another local gesture before this command.
        anyhow::ensure!(
            original.as_ptr() == Arc::as_ptr(ctl.project())
                && path == ctl.source()
                && request.target.revision == ctl.document_revision(),
            "Project changed before Forge could apply"
        );
        ctl.start_forge_edit(target.track, ForgeEdit::ApplyDraft(request))
    });
    if !s.notice.is_empty() {
        return;
    }
    if s.song.ctl.forge_edit_active() {
        if let Some(e) = &mut s.forge.editor {
            print_submitted(e);
        }
    } else {
        s.forge.editor = None;
        s.notice = if revision != s.song.ctl.document_revision() {
            "Forge patch applied · MIDI retained"
        } else {
            "Forge patch already current"
        }
        .into();
    }
}

fn print_submitted(e: &mut Editor) {
    e.submitted = true;
    if e.compare.comparing() {
        // The editor survives a compatibility print. A failed print should
        // resume the editable draft, never the inspected A/B point.
        let _ = e.compare.restore(&e.draft);
        let revision = explore::audition_revision(e);
        e.audition.pause_for_print(revision);
    }
}

/// Closing a pinned draft reveals the selected track's source. Its pane may
/// contain a different instrument, with neither of the Forge pedal buttons.
pub(super) fn pedal_key(s: &Studio, button: &'static str) -> &'static str {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::mounted(s, crate::workspace::Panel::Forge)
        && fx::source(s) != fx::Source::Forge
    {
        return "compose-forge";
    }
    let _ = s;
    button
}

pub(super) fn retry_key(s: &Studio) -> &'static str {
    match &s.forge.editor {
        None => pedal_key(s, "forge-edit"),
        Some(e) if e.submitted => e.page.key(),
        Some(e) if e.writable(s, e.draft.target()) && e.draft.dirty() => "forge-apply",
        Some(_) => "forge-cancel",
    }
}

pub(super) fn finished(s: &mut Studio, owner: Option<TrackId>) {
    let recover =
        owner.is_none() && !s.lost && s.forge.editor.as_ref().is_some_and(|e| e.current(s));
    if let Some(e) = &mut s.forge.editor
        && e.submitted
    {
        if owner == Some(e.draft.target().track) {
            s.forge.editor = None;
        } else {
            e.submitted = false;
            let retry = recover.then(|| explore::audition_revision(e));
            e.audition.finish_print(retry);
        }
    }
}

pub(super) fn cancel(s: &mut Studio, target: Target) {
    let keyboard = s.forge.playable || super::keybed::eligible(s);
    if let Some(e) = &mut s.forge.editor
        && !e.submitted
        && e.draft.target() == target
    {
        e.draft.cancel();
        if keyboard {
            crate::typing::cancel(s);
        }
        s.forge.replace = None;
        s.forge.editor = None;
        s.notice = "Forge patch cancelled".into();
    }
}

#[cfg(test)]
pub(super) fn view(s: &Studio, e: &Editor, t: Tokens, w: f32, h: f32) -> El {
    panel_view(s, e, t, w, h, &Dock::new(s, e.page.key(), t.accent))
}

pub(super) fn panel_view(s: &Studio, e: &Editor, t: Tokens, w: f32, h: f32, dock: &Dock) -> El {
    let target = e.draft.target();
    let current = e.current(s);
    let ready = e.writable(s, target);
    // On pedal entry the selected radio borrows the dock's single Tab stop.
    // Toolbar preview still owns navigation; its first move sets dock_cursor
    // and transfers the stop to the composite with its active descendant.
    let direct_entry = dock.enabled() && e.pedal_entry && s.forge.dock_cursor.is_none();
    // The canonical compare view is small and patch-free; rebuilding it per
    // frame keeps enablement, labels and the diff in lockstep with edits.
    // Cloning keeps frame rendering out of the session machine, which the
    // poll sync owns.
    let compare_view = e.compare.clone().view(&e.draft).ok();
    let comparing = e.compare.comparing();
    let mut tabs = row().center_y().gap(4.);
    let routes = format!("Modulation · {}", e.draft.routes().len());
    let section = super::ControlSection::ALL[s.forge.controls.group];
    let pages = [Page::Sound, Page::Matrix, Page::Perform];
    for (index, page) in pages.into_iter().enumerate() {
        let (name, tab_width) = match page {
            Page::Sound if w >= 760. => (
                if e.page == page {
                    "Sound"
                } else {
                    section.title()
                },
                82.,
            ),
            Page::Sound => ("Sound", 66.),
            Page::Matrix if w >= 760. => (routes.as_str(), 132.),
            Page::Matrix => ("Routes", 66.),
            Page::Perform => ("Perform", 66.),
        };
        let select = move |s: &mut Studio, delta: isize, tx: &mut rune::Tx| {
            let next = (index as isize + delta).rem_euclid(pages.len() as isize) as usize;
            choose_page(s, target, pages[next], tx);
        };
        let purpose = match page {
            Page::Sound => section.accessibility_caption(),
            Page::Matrix => "Modulation matrix: choose a source, target and signed amount",
            Page::Perform => "Performance mappings and examples",
        };
        let face = fx::button(t, page.key(), name, tab_width, e.page == page, true, |_| {})
            .role("radio")
            // Inactive tabs are outside the roving ring until activation.
            // Retain the old control's focus until choose_page moves it.
            .preserve_focus_on_press(true)
            .checked(e.page == page)
            .label(name)
            .help(if dock.enabled() {
                format!("{purpose}. Enter opens this page; Up and Down switch Forge pages.")
            } else {
                format!("{purpose}. Left and Right switch Forge pages.")
            })
            .press_on_return()
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| select(s, 0, tx))
            .on_step(move |s: &mut Studio, delta, tx| {
                select(s, if (delta as f64) < 0. { -1 } else { 1 }, tx);
            })
            .focusable(e.page == page);
        let face = dock.bind(face, page.key(), move |s, gesture, tx| match gesture {
            Gesture::Press => select(s, 0, tx),
            Gesture::Step(delta, _) => select(s, delta as isize, tx),
            _ => {}
        });
        tabs = tabs.child(if direct_entry && e.page == page {
            face.focusable(true)
                .focus_ring_for(page.key(), 2., 1., t.accent)
        } else {
            face
        });
    }
    let entry = e.page.key();
    let save_preset = (w >= 860.).then(|| super::preset_save::button(s, e, t, Some(dock)));
    let compare_enabled = compare_view
        .as_ref()
        .is_some_and(|view| view.compare_enabled)
        && !e.submitted
        && current;
    let compare_label = explore::status(e)
        .or_else(|| compare_view.as_ref().map(|view| view.compare_label.clone()))
        .unwrap_or_else(|| "Compare loaded patch".to_owned());
    // Keep the full action in accessibility and use a short face before
    // the toolbar runs out of space. Budget for the gutters and all gaps.
    let wide_actions = w >= 700.;
    let compare_button = fx::button(
        t,
        "forge-compare",
        if wide_actions { &compare_label } else if comparing { "A/B" } else { "Compare" },
        if wide_actions { 168. } else { 76. },
        comparing,
        compare_enabled || comparing,
        |_| {},
    )
    .label(compare_label.clone())
    .help("Inspect the loaded patch against your draft edits: hear and read what changed. Restore never loses edits.");
    let compare_button = if compare_enabled {
        comparison::bind(e, dock, compare_button, false)
    } else {
        compare_button
    };
    let audition_button = fx::button(
        t,
        "forge-audition",
        "Audition",
        if wide_actions { 86. } else { 74. },
        e.audition.enabled(),
        !e.submitted && current,
        |_| {},
    )
    .help(if let Some(problem) = e.audition.status() {
        format!("Audition silent: {problem}")
    } else if comparing {
        "Loop the selected preview through this instrument’s score.".to_owned()
    } else {
        "Hear the draft looped through its own score after each edit.".to_owned()
    });
    let audition_button = if e.submitted || !current {
        audition_button
    } else {
        dock.button(audition_button, "forge-audition", move |s, _tx| {
            if let Some(e) = &mut s.forge.editor {
                let on = !e.audition.enabled();
                e.audition.set_enabled(on);
            }
        })
    };
    let cancel_button = fx::button(
        t,
        "forge-cancel",
        "Cancel",
        62.,
        false,
        !e.submitted,
        |_| {},
    );
    let cancel_button = if e.submitted {
        cancel_button
    } else {
        dock.button(cancel_button, "forge-cancel", move |s, tx| {
            cancel(s, target);
            if s.forge.editor.is_none() {
                tx.focus(pedal_key(s, "forge-edit"), true);
            }
        })
    };
    let can_apply = ready && e.draft.dirty();
    let mut apply_button = fx::button(t, "forge-apply", "Apply", 62., true, can_apply, |_| {});
    if e.examples.is_selected(&e.draft) {
        apply_button = apply_button.help("Apply settings and Matrix as a custom patch. The draft name is not saved. Existing instrument and track labels may remain.");
    }
    let apply_button = if can_apply {
        dock.button(apply_button, "forge-apply", move |s, tx| {
            apply(s, target);
            dock::focus(s, tx, retry_key(s));
        })
    } else {
        apply_button
    };
    let initial = if dock.enabled() && !direct_entry {
        dock::ROOT
    } else {
        entry
    };
    let cutoff_selected = e.page == Page::Sound
        && !comparing
        && s.forge.dock_cursor.as_deref() == Some("forge-deep-filter1.cutoff")
        && s.forge.controls.group == rizz_vm::forge::control::ControlSection::Filter1 as usize;
    let bar = tabs
        // Re-enter on a successful browser replacement even if the same
        // editor was already mounted in the Devices panel.
        .key(if e.from_browser {
            "forge-browser-bar"
        } else {
            "forge-bar"
        })
        // Overflowing pages (two matrix rows at 1080p, tall cohesive
        // sections) scroll inside forge-viewport: the tabs and the
        // audition/cancel/apply actions must never scroll away with the
        // content. The panel fill keeps rows scrolling beneath invisible.
        .sticky_top(0.)
        .fill(t.panel)
        .on_mount(move |s: &mut Studio, tx| {
            if cutoff_selected && s.forge.controls.entry_for("filter1.cutoff").is_some() {
                // An exact-entry field mounted from the pedal owns focus.
                return;
            }
            if cutoff_selected {
                dock::focus(s, tx, "forge-deep-filter1.cutoff");
                tx.scroll_into_view("forge-readout-filter1.cutoff");
            } else {
                tx.focus(initial, true);
            }
        })
        .child(spacer());
    let bar = if let Some(save) = save_preset {
        bar.child(save)
    } else {
        bar
    };
    let bar = bar
        .child(compare_button)
        .child(audition_button)
        .child(cancel_button)
        .child(apply_button);
    let status = if e.submitted {
        "Rendering verified print…"
    } else if !current {
        "Source changed · cancel and reopen"
    } else if comparing {
        "Apply saves the draft"
    } else if e.examples.is_selected(&e.draft) {
        "Draft sound · Apply settings only"
    } else if compare_view.as_ref().is_some_and(|view| {
        view.modified
            && view.scalar_change_count == 0
            && view.route_change_count == 0
            && view.rate_pattern_change_count == 0
            && !view.preset_identity_changed
    }) {
        "Draft · local changes"
    } else if e.draft.dirty() && super::keybed::eligible(s) {
        "Draft · Play controls live · Audition for full draft"
    } else if e.draft.dirty() {
        "Draft · Apply to hear"
    } else {
        "Editing"
    };
    let status = if e.audition.enabled() && e.audition.status().is_some() {
        format!("{status} · audition silent")
    } else {
        status.to_owned()
    };
    let identity = e.title(s);
    let mut title = row()
        .center_y()
        .gap(8.)
        .h(20.)
        .child(
            text(status)
                .font(CAPTION)
                .color(if current { t.accent } else { t.warning }),
        )
        .child(
            text(identity.clone())
                .font(LABEL)
                .color(t.text)
                .min_w(0.)
                .truncate()
                .help_when_truncated(identity),
        );
    // The pedal fits in some narrow panels where the editor normally shows
    // only a promotion button. Keep the scrollable editor for the entire
    // pedal session, even when Right moves the ring off the cutoff.
    // A short dock may start with a promotion action. Once editing, keep
    // the controls mounted so shrinking the window preserves the draft's
    // active descendant and the next arrow still targets the same knob.
    let retain_editor = s.forge.controls.pedal_session
        || e.draft.dirty()
        || s.forge.controls.entry.is_some()
        || s.forge
            .dock_cursor
            .as_deref()
            .is_some_and(|key| key.starts_with("forge-deep-") || key.starts_with("forge-matrix-"));
    let enlarge = (w < 436. || h < 182.) && s.page != crate::Page::Devices && !retain_editor;
    if !enlarge
        && e.draft.dirty()
        && let Some(view) = &compare_view
    {
        title = title
            .sticky_top(36.)
            .fill(t.panel)
            .child(spacer())
            .child(changes::view(s, e, view, t, dock));
    } else if ready && h >= 182. && w >= 700. && (dock.enabled() || e.page == Page::Sound) {
        title = title.child(spacer().key("forge-hint-space")).child(
            text(if dock.enabled() {
                match e.page {
                    Page::Sound if w >= 900. => {
                        "← → move · ↑ ↓ adjust · Shift fine · Enter select/type · Delete reset"
                    }
                    Page::Matrix if w >= 900. => {
                        "← → move · ↑ ↓ adjust · PgUp/PgDn slot · Enter select"
                    }
                    _ => "← → move · ↑ ↓ adjust · Enter select",
                }
            } else {
                "PgUp/PgDn control · Shift fine · Enter type · Delete reset"
            })
            .key("forge-key-hint")
            .font(CAPTION)
            .color(t.secondary),
        );
    }
    // The dock can promote to Devices. Once there, repeating that action
    // cannot make a short window any taller: scroll the minimum editor.
    // 3 tabs, Compare, Audition, Cancel and Apply, 7 gaps and 16px inset.
    let width = w.max(516.);
    let mut height = h.max(if enlarge { 108. } else { 182. });
    // The cohesive ADSR section has a canonical minimum height the shared
    // contract will not shrink below. Grow the panel so the outer viewport
    // scrolls the full section instead of clipping it.
    let group = s.forge.controls.group;
    let sound_cohesive = e.page == Page::Sound
        && (super::vsection::voice_section(group)
            || super::adsr::envelope_number(group).is_some()
            || super::fresponse::filter_number(group).is_some()
            || super::osection::oscillator_number(group).is_some()
            || super::macstrip::macro_section(group)
            || super::lfosection::lfo_number(group).is_some());
    let cohesive_section = sound_cohesive || e.page == Page::Matrix;
    let show_routing = !dock.enabled() && w >= 856. && h >= 332.;
    if sound_cohesive {
        let needed = if super::vsection::voice_section(group) {
            super::vsection::required_height(width - 16.)
        } else if super::adsr::envelope_number(group).is_some()
            && super::adsr::short_performance(s, width - 16., height - 78.)
        {
            // Combined group/envelope row plus the control strip.
            86. + (super::adsr::NAV_HEIGHT - 34.)
        } else if let Some(env_n) = super::adsr::envelope_number(group) {
            super::adsr::required_height(s, &e.draft, env_n, width - 16.)
        } else if super::fresponse::filter_number(group).is_some() {
            super::fresponse::required_height(width - 16.)
        } else if super::osection::oscillator_number(group).is_some() {
            super::osection::required_height(width - 16.)
        } else if super::macstrip::macro_section(group) {
            super::macstrip::required_height(width - 16.)
        } else {
            super::lfosection::required_height(width - 16.)
        };
        // Content is the nav row (28 + 6 gap) above the cohesive section;
        // omitting it clips the lowest lanes inside the panel no matter
        // how far the outer viewport scrolls.
        height = height.max(78. + 34. + needed);
    } else if e.page == Page::Matrix {
        // The cohesive matrix grows with occupied rows; the viewport scrolls
        // the full canonical height rather than clipping routes. The read-only
        // destination inspection below it adds its own measured height.
        let inspect = matrix_inspect::required_height(&e.draft, width - 16.);
        let inspect = if inspect > 0. {
            inspect + matrix_inspect::PAGE_GAP
        } else {
            0.
        };
        let needed = matrix::required_height(&e.draft, width - 16.)
            + inspect
            + if show_routing { routing::HEIGHT } else { 0. };
        height = height.max(78. + needed);
    } else if e.page == Page::Perform && !enlarge && !comparing {
        height = height.max(78. + 200.);
    }
    if comparing
        && !enlarge
        && let Some(view) = &compare_view
    {
        // Make every diff reachable through the editor's existing viewport,
        // even when the draft has fewer Matrix rows than the applied patch.
        let lines = view.changes.len()
            + usize::from(view.omitted_change_count > 0)
            + view.route_change_count;
        height = height.max(78. + 48. + explore::height(&e.draft) + 22. * lines as f32);
    }
    let (bw, bh) = (width - 16., height - 78.);
    let mut shortcut = None;
    let content = if enlarge {
        let face = fx::button(
            t,
            "forge-enlarge",
            "Open full Devices",
            152.,
            false,
            true,
            |_| {},
        );
        let promote = dock.button(face, "forge-enlarge", move |s, tx| {
            super::reveal(s);
            tx.focus(entry, true);
        });
        // Keep the smallest printed dock's Zoom/Cancel path. With room for
        // the header, section navigation and a row, or a live key strip
        // sharing that space, expose Voice in the same vertical viewport.
        if dock.enabled()
            && w >= 516.
            && e.page == Page::Sound
            && super::vsection::voice_section(group)
            && (h >= 78. + 34. + 30.
                || s.song
                    .doc()
                    .track(target.track)
                    .is_some_and(|track| super::model::live_midi(track)))
        {
            title = title.child(spacer()).child(
                text("Scroll for Polyphony and Glide")
                    .font(CAPTION)
                    .color(t.secondary),
            );
            height += 36.;
            shortcut = Some(promote);
            controls::view(s, &e.draft, &e.viz, t, (bw, bh), ready, dock).key("forge-sound-page")
        } else {
            promote
        }
    } else if comparing {
        if let Some(view) = &compare_view {
            compare_surface(view, e, t, bw, bh, dock)
        } else {
            col().size(bw, bh)
        }
    } else {
        match e.page {
            Page::Sound => controls::view(s, &e.draft, &e.viz, t, (bw, bh), ready, dock)
                .key("forge-sound-page"),
            Page::Matrix => {
                let inspect = matrix_inspect::required_height(&e.draft, bw);
                let gap = if inspect > 0. {
                    matrix_inspect::PAGE_GAP
                } else {
                    0.
                };
                let mut body = col().size(bw, bh);
                if show_routing {
                    body = body.child(routing::view(s, e, t, bw));
                }
                body.child(
                    col()
                        .key("forge-routing-details")
                        .gap(gap)
                        .child(
                            matrix::view(s, &e.draft, t, bw, bh, ready, dock)
                                .key("forge-matrix-page"),
                        )
                        .child(matrix_inspect::view(&e.draft, t, bw, ready, dock)),
                )
            }
            Page::Perform => col()
                .items_center()
                .gap(12.)
                .child(expressive::view(s, e, t, dock))
                .child(performance(e, t, ready, dock)),
        }
    };
    let panel = col()
        .key(if dock.enabled() {
            "forge-patch-panel"
        } else {
            dock::ROOT
        })
        .role("group")
        .label("Forge patch editor")
        .size(width, height)
        .min_w(width)
        .min_h(height)
        .padding(8.)
        .gap(6.)
        .fill(t.panel)
        .radius(t.panel_radius)
        .child(bar)
        .child(title)
        .child(if cohesive_section {
            // Cohesive sections are canonical full-width frames: top-aligned
            // so the section reads as one instrument surface rather than
            // floating in the middle of a tall editor.
            el().size(bw, bh).child(content)
        } else {
            el().size(bw, bh).center().child(content)
        });
    let panel = if let Some(shortcut) = shortcut {
        panel.child(shortcut)
    } else {
        panel
    };
    // Keep the editor mounted across keyboard reflow and matrix edits.
    // Recreating its bar would send focus back to the initial control.
    {
        let inner = if width > w {
            row().size(w, height).min_h(height).scroll_x().child(panel)
        } else {
            panel
        };
        col()
            .key("forge-viewport")
            .size(w, h)
            .scroll(rune::ScrollSpec::default())
            .on_layout_tx(|s: &mut Studio, _, tx| {
                // The ring's active control must never hide: a dock or window
                // resize reflows the content under a constant scroll offset,
                // so re-reveal the selection whenever this viewport's own
                // geometry changes. Scrolling inside the viewport does not
                // move the viewport itself, so manual scrolls stay untouched.
                if let Some(key) = s.forge.dock_cursor.clone() {
                    tx.scroll_into_view(key);
                }
            })
            .child(inner)
    }
}

/// Direct source selection for the full editor. The existing matrix remains
/// the sole amount editor, including fine steps, automation and cancellation.
pub(super) mod routing {
    use super::*;
    use rizz_vm::forge::{
        control::ScalarControl,
        modulation::{SOURCES, destinations},
    };

    pub(super) const HEIGHT: f32 = 164.;

    fn family(key: &str) -> Option<(&'static str, &str)> {
        for (prefix, name) in [("lfo", "LFO"), ("env", "Envelope"), ("macro", "Macro")] {
            if let Some(n) = key.strip_prefix(prefix) {
                return Some((name, n));
            }
        }
        None
    }

    pub(in crate::forge) fn source_name(key: &str) -> String {
        if let Some((name, n)) = family(key) {
            return format!("{name} {n}");
        }
        match key {
            "velocity" => "Velocity",
            "key" => "Key tracking",
            "wheel" => "Mod wheel",
            "random" => "Random",
            "pressure" => "Pressure",
            "bend" => "Pitch bend",
            "constant" => "Constant",
            _ => key,
        }
        .to_owned()
    }

    pub(in crate::forge) fn target_name(key: &str) -> &str {
        match key {
            "filter1.cutoff" => "Cutoff A",
            "filter2.cutoff" => "Cutoff B",
            "osc1.pos" => "Wave A",
            "osc2.pos" => "Wave B",
            "osc1.level" => "Level A",
            "osc2.level" => "Level B",
            "glide.time" => "Glide time",
            _ => key,
        }
    }

    fn selected(e: &Editor) -> &'static str {
        let key = e
            .route_source
            .as_deref()
            .or_else(|| e.draft.routes().first()?.get("source")?.as_str());
        SOURCES
            .into_iter()
            .find(|&s| Some(s) == key)
            .unwrap_or(SOURCES[0])
    }

    fn available(s: &Studio, target: Target) -> bool {
        !s.forge.playable
            && surface::available(s, target)
            && s.forge
                .editor
                .as_ref()
                .is_some_and(|e| e.page == Page::Matrix)
    }

    fn sources(s: &Studio, e: &Editor, t: Tokens, w: f32) -> El {
        let target = e.draft.target();
        let session = s.session_id;
        let ready = available(s, target);
        let active = selected(e);
        let choose = move |s: &mut Studio, tx: &mut rune::Tx, source: &'static str| {
            if session == s.session_id
                && available(s, target)
                && let Some(e) = &mut s.forge.editor
            {
                e.route_source = Some(source.to_owned());
                dock::focus(s, tx, format!("forge-source-{source}"));
            }
        };
        // The single radio stop follows visual order, including the macros
        // before the second row of performance signals.
        let mut order = SOURCES;
        order.sort_by_key(|key| family(key).is_none());
        let numbers = order.iter().take_while(|key| family(key).is_some()).count();
        let others = order.len() - numbers;
        // Three family labels above, one expression label below, 4pt gutters.
        let number_width = (w - 3. * 74. - (numbers + 2) as f32 * 4.) / numbers as f32;
        let other_width = (w - 88.) / others as f32 - 4.;
        let mut numbered = row().center_y().gap(4.);
        let mut other = row()
            .center_y()
            .gap(4.)
            .child(text("Expression").w(88.).font(CAPTION).color(t.secondary));
        for (i, key) in order.into_iter().enumerate() {
            let name = source_name(key);
            let group = family(key);
            let (caption, width) = if let Some((family, n)) = group {
                if n == "1" {
                    numbered = numbered.child(
                        text(family.to_owned())
                            .w(74.)
                            .font(CAPTION)
                            .color(t.secondary),
                    );
                }
                (n, number_width)
            } else {
                (name.as_str(), other_width)
            };
            let used = e.draft.routes().iter().any(|r| r["source"] == key);
            let mut button = fx::button(
                t,
                format!("forge-source-{key}"),
                caption,
                width,
                key == active,
                ready,
                |_| {},
            )
            .h(26.)
            .role("radio")
            .checked(key == active)
            .label(if used {
                format!("{name}, assigned")
            } else {
                name.clone()
            })
            .help(format!(
                "{name} · arrows select a source. A dot marks assigned targets."
            ));
            if used {
                button = button.child(el().absolute(width - 9., 5.).size(4., 4.).radius(2.).fill(
                    if key == active {
                        t.background
                    } else {
                        t.accent
                    },
                ));
            }
            if ready {
                let prev = order[(i + order.len() - 1) % order.len()];
                let next = order[(i + 1) % order.len()];
                button = button
                    .press_on_return()
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| choose(s, tx, key))
                    .on_step(move |s: &mut Studio, delta, tx| {
                        choose(s, tx, if (delta as f64) < 0. { prev } else { next });
                    })
                    .focusable(key == active);
            }
            if group.is_none() {
                other = other.child(button);
            } else {
                numbered = numbered.child(button);
            }
        }
        col()
            .key("forge-sources")
            .role("group")
            .label("Modulation source")
            .gap(4.)
            .child(numbered)
            .child(other)
    }

    pub(super) fn view(s: &Studio, e: &Editor, t: Tokens, w: f32) -> El {
        let draft = &e.draft;
        let source = selected(e);
        let name = source_name(source);
        let routes = draft.routes_from(source);
        let free = draft.first_free_route_slot();
        let target = draft.target();
        let revision = draft.edit_revision();
        let session = s.session_id;
        let ready = available(s, target);
        let inner = w - 16.;
        let width = (inner - 6. * (destinations().len() - 1) as f32) / destinations().len() as f32;
        // Retire captured/queued clicks if the source, owner or draft changes.
        let mut cards = row().gap(6.).key(format!(
            "forge-links-{session}-{target:?}-{source}-{revision}"
        ));
        for d in destinations() {
            let dest = d.key;
            let label = target_name(dest);
            let base = ScalarControl::bind(draft, dest).map_or_else(|| "—".into(), |c| c.readout());
            let mut matching = routes.iter().filter(|r| r.destination == dest);
            let first = matching.next();
            let occupied = first.map(|r| r.slot);
            let (amount, hint) = if let Some(r) = first {
                let depth = format!("{:+.1}%", r.depth * 100.);
                let via = r
                    .via
                    .map_or_else(String::new, |key| format!(" via {}", source_name(key)));
                let more = matching.count();
                let detail = format!(
                    "Edit slot {}{via}, manual amount {depth}. Automation may override this amount.",
                    r.slot
                );
                (
                    if more == 0 {
                        depth
                    } else {
                        format!("{depth} · +{more}")
                    },
                    detail,
                )
            } else if free.is_some() {
                (
                    "+ Route".into(),
                    "Add at zero and adjust the manual amount.".to_owned(),
                )
            } else {
                ("Full".into(), "All slots are in use.".to_owned())
            };
            let help = format!("{name} → {label}. Base {base}. {hint}");
            let enabled = ready && occupied.or(free).is_some();
            let ink = if first.is_some() {
                t.accent
            } else {
                t.secondary
            };
            let mut card = col()
                .size(width, 62.)
                .items_center()
                .gap(2.)
                .key(format!("forge-target-{dest}"))
                .role("button")
                .label(help.clone())
                .help(help)
                .fill(t.raised)
                .radius(t.control_radius)
                .border(1., if first.is_some() { t.accent } else { t.stroke })
                .child(text(label.to_owned()).font(LABEL).color(t.text))
                .child(
                    text(format!("Base {base}"))
                        .key(format!("forge-base-{dest}"))
                        .font(CAPTION)
                        .color(t.secondary),
                )
                .child(
                    text(amount)
                        .key(format!("forge-amount-{dest}"))
                        .font(LABEL)
                        .color(ink),
                );
            if enabled {
                card = card
                    .focusable(true)
                    .press_on_return()
                    .focus_ring(2., 1., t.text)
                    .hover_fill(t.stroke)
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                        if tx.key_repeat()
                            || session != s.session_id
                            || !available(s, target)
                            || !s.forge.editor.as_ref().is_some_and(|e| {
                                e.draft.edit_revision() == revision && selected(e) == source
                            })
                        {
                            return;
                        }
                        let Some(slot) = occupied.or(free) else {
                            return;
                        };
                        if occupied.is_none() {
                            if let Err(error) = matrix::check_route_automation(s, target, slot) {
                                s.notice = error;
                                return;
                            }
                            edit(s, target, |draft| {
                                if draft.first_free_route_slot() != Some(slot) {
                                    return Err("Modulation slot changed".into());
                                }
                                draft.route(
                                    slot,
                                    Some(serde_json::json!({
                                        "slot":slot, "source":source, "dest":dest, "depth":0.
                                    })),
                                )
                            });
                            if !s.notice.is_empty() {
                                return;
                            }
                        }
                        let key = format!("forge-matrix-{slot}-depth");
                        dock::focus(s, tx, &key);
                        tx.scroll_into_view(key);
                    });
            } else {
                card = card.disabled(true);
            }
            cards = cards.child(card);
        }
        let hint = if free.is_some() {
            "New routes start at 0% · select a target, then drag its manual amount below."
        } else {
            "All slots in use · select an amount to edit it, or remove a route below."
        };
        let heading = text(format!("{name} → Targets"))
            .key("forge-routing-source")
            .font(LABEL)
            .color(t.accent);
        col()
            .size(w, HEIGHT)
            .key("forge-routing")
            .role("group")
            .label("Route modulation")
            .padding(8.)
            .gap(5.)
            .radius(t.panel_radius)
            .fill(t.background)
            .child(sources(s, e, t, inner))
            .child(
                row()
                    .h(18.)
                    .center_y()
                    .gap(14.)
                    .child(heading)
                    .child(text(hint).font(CAPTION).color(t.secondary)),
            )
            .child(cards)
    }
}

fn performance(e: &Editor, t: Tokens, ready: bool, dock: &Dock) -> El {
    let target = e.draft.target();
    let mut knobs = row().center_y().gap(8.);
    let maps = e.draft.mappings(&e.mappings);
    let mut rates = row().center_y().gap(4.);
    if maps.is_empty() {
        if e.examples.is_selected(&e.draft) {
            return col()
                .items_center()
                .gap(4.)
                .key("forge-example-no-bank")
                .child(
                    text("Bank performance controls unavailable · edit the sound or modulation.")
                        .font(CAPTION)
                        .color(t.secondary),
                )
                .child(
                    text("Apply saves settings only · existing labels may remain.")
                        .font(CAPTION)
                        .color(t.secondary),
                );
        }
        let can_try = ready && !e.dirty();
        let face = fx::button(
            t,
            "forge-try-wobble",
            "Try Wobble 1/8T",
            144.,
            false,
            can_try,
            |_| {},
        )
        .press_on_return()
        .help("Load a Wobble preset into the draft. Apply keeps it; Cancel restores the track.");
        let button =
            if can_try {
                dock.button(face, "forge-try-wobble", move |s, tx| {
                    if !s.forge.editor.as_ref().is_some_and(|e| {
                        e.writable(s, target) && !e.dirty() && e.page == Page::Perform
                    }) || s.forge.controls.entry.is_some()
                    {
                        s.notice = "Finish your Forge edit first".into();
                        return;
                    }
                    edit(s, target, |draft| draft.select(&preset("Wobble 1/8T")?));
                    if s.notice.is_empty() {
                        s.forge.controls = Default::default();
                        dock::focus(s, tx, "forge-tab-Perform");
                        tx.instant();
                    }
                })
            } else {
                face
            };
        return col()
            .key("forge-perform-empty")
            .gap(8.)
            .child(
                text("Wobble and Bass presets have performance controls.")
                    .font(LABEL)
                    .color(t.secondary),
            )
            .child(button)
            .child(
                text(if can_try {
                    "Try it here, then Apply or Cancel."
                } else {
                    "Finish your edit before trying another preset."
                })
                .font(CAPTION)
                .color(t.secondary),
            );
    }
    for mapping in maps {
        if mapping.key == "lfo1.sync" {
            rates = rates.child(text(mapping.label.clone()).font(CAPTION).color(t.text));
            let sync = e.draft.value(&mapping.key);
            let selected = WOBBLE_RATES.iter().position(|&rate| {
                sync.as_ref().and_then(|v| v.as_str()) == Some(rate)
                    && e.draft.patch()["set"].get("lfo1.pattern").is_none()
            });
            for (index, &rate) in WOBBLE_RATES.iter().enumerate() {
                let choose = move |s: &mut Studio, tx: &mut rune::Tx, next: usize| {
                    let rate = WOBBLE_RATES[next];
                    edit(s, target, |d| d.wobble_rate(rate));
                    if s.notice.is_empty() {
                        dock::focus(s, tx, format!("forge-rate-{rate}"));
                    }
                    tx.instant();
                };
                let button = fx::button(
                    t,
                    format!("forge-rate-{rate}"),
                    rate,
                    44.,
                    selected == Some(index),
                    ready,
                    |_| {},
                )
                .role("radio")
                .checked(selected == Some(index))
                .help(if dock.enabled() {
                    "Enter selects this rate; Up and Down change it."
                } else {
                    "Left and Right change the wobble rate."
                });
                rates = rates.child(if ready {
                    let step = move |s: &mut Studio, tx: &mut rune::Tx, back: bool| {
                        let n = WOBBLE_RATES.len();
                        choose(s, tx, (index + if back { n - 1 } else { 1 }) % n);
                    };
                    let button = button
                        .press_on_return()
                        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| choose(s, tx, index))
                        .on_step(move |s: &mut Studio, delta, tx| {
                            step(s, tx, (delta as f64) < 0.);
                        })
                        .focusable(index == selected.unwrap_or(0));
                    dock.bind(
                        button,
                        format!("forge-rate-{rate}"),
                        move |s, gesture, tx| match gesture {
                            Gesture::Press => choose(s, tx, index),
                            Gesture::Step(delta, _) => step(s, tx, delta < 0),
                            _ => {}
                        },
                    )
                } else {
                    button
                });
            }
        } else if let Some(max) = mapping.performance_max() {
            let plain = e.draft.plain(&mapping.key);
            let mut pair = row().center_y().gap(3.);
            for (label, sign) in [("−", -1.), ("+", 1.)] {
                let m = mapping.clone();
                let key = format!("forge-perform-{}-{label}", m.key);
                let enabled = ready && plain.is_some();
                let face = fx::button(t, &key, label, 40., false, enabled, |_| {})
                    .label(format!("{} {label}", mapping.label));
                pair = pair.child(if enabled {
                    dock.button(face, key, move |s, _| {
                        edit(s, target, |d| {
                            let v = d.plain(&m.key).ok_or("Missing performance destination")?;
                            let hi = f64::from(max);
                            d.performance(&m, (v + sign * hi / 100.).clamp(0., hi))
                        });
                    })
                } else {
                    face
                });
            }
            let readout = plain.map_or_else(|| "—".into(), |v| format!("{v:.3}"));
            knobs = knobs.child(
                col()
                    .key(format!("forge-perform-pair-{}", mapping.key))
                    .items_center()
                    .gap(3.)
                    .child(
                        text(format!("{} {readout}", mapping.label))
                            .font(CAPTION)
                            .color(t.text),
                    )
                    .child(pair),
            );
        }
    }
    if e.draft.shaper_requested() {
        let face = fx::button(
            t,
            "forge-unlink",
            "Unlink Shaper",
            108.,
            false,
            ready,
            |_| {},
        );
        rates = rates.child(if ready {
            dock.button(face, "forge-unlink", move |s, tx| {
                edit(s, target, |d| {
                    d.unlink_shaper();
                    Ok(())
                });
                dock::focus(s, tx, Page::Perform.key());
            })
        } else {
            face
        });
    }
    col()
        .key("forge-perform-page")
        .items_center()
        .gap(8.)
        .child(rates)
        .child(knobs)
}

#[cfg(test)]
#[path = "voice_entry_tests.rs"]
mod voice_entry_tests;

#[cfg(all(
    test,
    feature = "workspace-experimental",
    feature = "manifold-experimental"
))]
#[path = "pattern_tests.rs"]
mod pattern_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};
    use rizzdaw_rune::controller::forge::ForgeEditPoll;
    use rune::{Cx, Env, Runtime};
    use std::{fs, time::Duration};

    thread_local! {
        static CLOSE_RESPONSES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn wait(s: &mut Studio) -> anyhow::Result<TrackId> {
        for _ in 0..5_000 {
            match s.song.ctl.poll_forge_edit() {
                ForgeEditPoll::Running => std::thread::sleep(Duration::from_millis(2)),
                ForgeEditPoll::None => anyhow::bail!("missing Forge print"),
                ForgeEditPoll::Finished(result) => {
                    finished(s, result.as_ref().ok().map(|done| done.track));
                    return result.map(|done| done.track).map_err(anyhow::Error::msg);
                }
            }
        }
        anyhow::bail!("Forge print timed out")
    }

    // These compatibility fixtures exercise asynchronous print completion,
    // stale jobs and print failures. Browser Apply now binds MIDI directly.
    fn start_compat_print(s: &mut Studio, track: TrackId) -> anyhow::Result<()> {
        s.song.ctl.start_forge_edit(
            track,
            ForgeEdit::ApplyPreset {
                preset: presets::ALL[0].name.into(),
            },
        )?;
        s.forge.open = true;
        Ok(())
    }

    fn instrument() -> anyhow::Result<(Folder, Studio, TrackId)> {
        let (folder, mut s, track) = midi_fixture()?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        Ok((folder, s, track))
    }

    fn midi_fixture() -> anyhow::Result<(Folder, Studio, TrackId)> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        Ok((folder, s, track))
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compose_forge_action_row_and_graphical_tabs_keep_one_editor() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("workspace-compose");
        rt.settle_all();
        rt.click("wui-tab-precision");
        rt.settle_all();
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.target().track, track);
        let target = draft.target();
        assert!(rt.find("wui-prec-env1.attack").is_some());
        let [left, _, width, _] = rt.presented("forge-editor").unwrap().0;
        let mut edge = left;
        for (key, minimum) in [
            ("forge-compare", 150.),
            ("forge-audition", 78.),
            ("forge-cancel", 55.),
            ("forge-apply", 55.),
        ] {
            let [x, _, w, _] = rt.presented(key).unwrap().0;
            assert!(
                x >= edge - 0.5 && w >= minimum && x + w <= left + width + 0.5,
                "{key} clipped or crowded: {x} + {w}; editor {left} + {width}"
            );
            edge = x + w;
        }
        for (tab, body) in [
            ("wui-tab-grains", "grain-panel"),
            ("wui-tab-eq", "eq-panel"),
            ("wui-tab-precision", "wui-prec-env1.release"),
        ] {
            rt.click(tab);
            rt.settle_all();
            assert!(rt.find(body).is_some(), "missing {body}");
            assert!(rt.find("arrangement").is_some());
            let current = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(current.target(), target);
            assert!(!current.dirty());
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compose_env1_bends_and_retrigger_fit_the_1080p_pane() -> anyhow::Result<()> {
        let (_folder, mut s, _) = instrument()?;
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_open = true;
        s.layout
            .set_bottom_tab_height(crate::layout::BottomTab::Editor, 420.);
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        crate::workspace::open(&mut s);
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.click("forge-edit");
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.settle_all();
        rt.frame(0.016);
        let [left, top, width, height] = rt
            .presented("compose-pane-forge")
            .expect("Forge in Compose")
            .0;
        for key in [
            "forge-adsr1-preview",
            "forge-adsr-lanes",
            "forge-adsr-curve-lanes",
            "forge-adsr-retrigger",
            "forge-adsr1-reset",
        ] {
            let [x, y, w, h] = rt
                .presented(key)
                .unwrap_or_else(|| panic!("missing {key}"))
                .0;
            assert!(
                w > 0.
                    && h > 0.
                    && x >= left - 1.
                    && y >= top - 1.
                    && x + w <= left + width + 1.
                    && y + h <= (top + height).min(1080.) + 1.,
                "clipped {key}: {x} {y} {w} {h} in {left} {top} {width} {height}"
            );
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compose_split_keeps_arrangement_and_draft_across_resize_and_tabs() -> anyhow::Result<()> {
        let (_folder, mut s, _) = instrument()?;
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        let doc = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("workspace-compose");
        rt.settle_all();
        for key in [
            "arrangement",
            "notes-editor",
            "forge-edit",
            "compose-divider",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        rt.click("forge-edit");
        rt.settle_all();
        assert!(rt.find("forge-editor").is_some());
        let (x, y) = rt.find("compose-divider").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 64., y);
        rt.frame(0.016);
        rt.pointer_up(x + 64., y);
        rt.settle_all();
        assert!(rt.find("compose-divider").unwrap().0 > x + 30.);
        rt.click("wui-tab-automation");
        rt.settle_all();
        assert!(rt.state.automation_visible());
        assert!(rt.find("automation-panel").is_some());
        assert!(rt.find("notes-editor").is_none());
        let (gx, gy) = rt.find("compose-grip").unwrap();
        let (ax, ay) = rt.find("compose-pane-automation").unwrap();
        rt.pointer_down(gx, gy);
        rt.pointer_move(ax, ay + 110.);
        rt.frame(0.016);
        assert!(rt.find("compose-snap").is_some());
        assert!(rt.find("notes-editor").is_none());
        rt.update(|s, tx| assert!(crate::workspace::escape(s, tx)));
        rt.pointer_up(ax, ay + 110.);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find("compose-snap").is_none());
        assert!(rt.find("notes-editor").is_none());
        // A new stack reveals the previously hidden Piano Roll. Tab drops
        // must rejoin it without closing the instrument or writing history.
        rt.click("compose-move");
        rt.settle_all();
        rt.click("compose-drop-2-Below");
        rt.settle_all();
        for key in ["automation-panel", "notes-editor", "forge-editor"] {
            assert!(rt.find(key).is_some(), "split missing {key}");
        }
        rt.click("compose-move");
        rt.settle_all();
        rt.click("compose-drop-2-Tab");
        rt.settle_all();
        assert!(rt.find("notes-editor").is_none());
        assert!(rt.find("automation-panel").is_some());
        rt.click("compose-left");
        rt.settle_all();
        assert!(rt.find("forge-editor").is_none());
        assert!(rt.find("arrangement").is_none());
        assert!(rt.state.forge.editor.is_some());
        rt.click("compose-left");
        rt.settle_all();
        rt.click("wui-tab-notes");
        rt.settle_all();
        assert!(!rt.state.automation_visible());
        for key in ["arrangement", "notes-editor", "forge-editor"] {
            assert!(rt.find(key).is_some(), "not restored: {key}");
        }
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    // Runtime::new has no AppSpec capture hook. Route through Studio's actual
    // capture function before delivering unclaimed keys to the focused tree.
    fn captured_key(rt: &mut Runtime<Studio>, k: rune::Key) -> bool {
        captured_event(rt, rune::KeyEvent::from(k))
    }

    fn captured_event(rt: &mut Runtime<Studio>, ev: rune::KeyEvent) -> bool {
        let mut captured = false;
        rt.update(|s, tx| captured = crate::studio_key_capture(s, &ev, tx));
        if !captured {
            rt.key(ev.clone());
        }
        rt.key_up(ev);
        rt.frame(0.016);
        captured
    }

    // A focusable node count alone cannot prove Tab leaves the composite or
    // that returning to it preserves the musician's active control.
    fn check_dock_handoff(rt: &mut Runtime<Studio>) {
        let active = active_control(rt);
        let tab = |rt: &mut Runtime<Studio>, shift| {
            let mut ev = rune::KeyEvent::from(rune::Key::Tab);
            ev.mods.shift = shift;
            assert!(!captured_event(rt, ev), "Studio intercepted Tab");
        };
        for (back, neighbor) in [(false, "resize-bottom"), (true, "bottom-close")] {
            tab(rt, back);
            assert_eq!(rt.presented_focus_key(), Some(neighbor));
            tab(rt, !back);
            assert_eq!(active_control(rt), active);
        }
    }

    fn active_control(rt: &Runtime<Studio>) -> String {
        fn find(v: &serde_json::Value) -> Option<&str> {
            if v["key"] == dock::ROOT {
                return v["activeDescendant"].as_str();
            }
            v["children"].as_array()?.iter().find_map(find)
        }
        assert_eq!(rt.presented_focus_key(), Some(dock::ROOT));
        let tree = rt.accessibility_json();
        let active = find(&tree).expect("named editor descendant");
        // A present, named descendant may still be entirely outside its
        // scrollport. Check the painted intersection for both focus targets.
        let elements = rt.elements();
        for key in [dock::ROOT, active] {
            let target = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            let [x, y, w, h] = target.rect;
            let (mut left, mut top, mut right, mut bottom) = (x, y, x + w, y + h);
            for ancestor in &elements {
                if ancestor.exiting
                    || !(ancestor.clips || ancestor.key.as_deref() == Some("studio"))
                {
                    continue;
                }
                if target
                    .path
                    .strip_prefix(&ancestor.path)
                    .is_some_and(|tail| tail.starts_with('/'))
                {
                    let [x, y, w, h] = ancestor.rect;
                    left = left.max(x);
                    top = top.max(y);
                    right = right.min(x + w);
                    bottom = bottom.min(y + h);
                }
            }
            assert!(
                left < right && top < bottom && !target.inert && !target.disabled,
                "unavailable keyboard target {key}: {:?}, visible bounds {left},{top}..{right},{bottom}",
                target.rect
            );
        }
        active.to_owned()
    }

    // Reveals follow their targets while growth and layout springs run, so a
    // freshly navigated control legitimately arrives over several frames —
    // the same asynchronous settle the resize cascade needs. Wait for the
    // geometry to stabilise before asserting visibility; bounded so a
    // genuinely stuck cascade still fails instead of spinning forever.
    fn settle(rt: &mut Runtime<Studio>) {
        let snapshot = |rt: &Runtime<Studio>| {
            rt.elements()
                .iter()
                .filter_map(|e| e.key.clone().map(|k| (k, e.rect)))
                .collect::<Vec<_>>()
        };
        let mut last = snapshot(rt);
        let mut calm = 0;
        for _ in 0..90 {
            rt.frame(0.016);
            let now = snapshot(rt);
            let stable = now.len() == last.len()
                && now.iter().zip(&last).all(|((ak, ar), (bk, br))| {
                    ak == bk && (0..4).all(|i| (ar[i] - br[i]).abs() < 0.05)
                });
            if stable {
                calm += 1;
                if calm >= 3 {
                    return;
                }
            } else {
                calm = 0;
            }
            last = now;
        }
    }

    fn reach(rt: &mut Runtime<Studio>, wanted: &str) {
        // Bounded, including the largest Sound and Perform pages. Never spin
        // on a missing or disabled control.
        let mut visited = Vec::new();
        for _ in 0..24 {
            settle(rt);
            let active = active_control(rt);
            if active == wanted {
                return;
            }
            if visited.contains(&active) {
                break;
            }
            visited.push(active);
            key(rt, rune::Key::Right);
        }
        panic!("{wanted} unreachable: {visited:?}");
    }

    // Record each page before checking the window-wide limit. A toolbar
    // overrun must not prevent us from exercising the remaining interactions.
    #[derive(Default)]
    struct FocusBudget(Vec<(&'static str, Vec<String>)>);

    fn enable_both_history_actions(s: &mut Studio, track: TrackId) -> anyhow::Result<()> {
        s.song.ctl.set_volume(track, -7.)?;
        assert!(s.song.ctl.undo()?);
        s.song.reindex();
        let history = s.song.ctl.undo_stack();
        assert!(history.can_undo() && history.can_redo());
        Ok(())
    }

    impl FocusBudget {
        fn record(&mut self, page: &'static str, rt: &Runtime<Studio>) {
            let elements = rt.elements();
            let root = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(dock::ROOT))
                .expect("mounted Forge editor");
            let stops: Vec<_> = elements
                .iter()
                .filter(|e| e.focusable && !e.inert && !e.exiting)
                .map(|e| {
                    // The prefix check below cannot catch unnamed controls or
                    // a shared widget with a key outside the forge-* namespace.
                    assert!(
                        !e.path
                            .strip_prefix(&root.path)
                            .is_some_and(|tail| tail.starts_with('/')),
                        "{page}: extra Forge focus stop {:?} at {}",
                        e.key,
                        e.path
                    );
                    e.key.clone().unwrap_or_default()
                })
                .collect();
            assert!(stops.iter().any(|k| k == "arrangement"));
            eprintln!("Forge dock {page}: {} stops {stops:?}", stops.len());
            for name in ["Undo", "Redo"] {
                assert!(stops.iter().any(|k| k == name), "{page}: missing {name}");
            }
            assert_eq!(
                stops
                    .iter()
                    .filter(|k| k.starts_with("forge-"))
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                [dock::ROOT]
            );
            active_control(rt);
            self.0.push((page, stops));
        }

        fn check(self) {
            let counts: Vec<_> = self
                .0
                .iter()
                .map(|(page, stops)| (*page, stops.len()))
                .collect();
            let (page, stops) = self.0.iter().max_by_key(|(_, stops)| stops.len()).unwrap();
            let outside = stops
                .iter()
                .filter(|key| key.as_str() != dock::ROOT)
                .count();
            assert!(
                stops.len() <= 24,
                "window focus stops {counts:?}; {page}: {outside} outside Forge + one editor (window limit 24): {stops:?}"
            );
        }
    }

    #[test]
    fn forge_access_pedal_return_and_bypass_status() -> anyhow::Result<()> {
        pedal_keyboard((1440., 900.), false)
    }

    #[test]
    fn forge_access_compact_devices_pedal() -> anyhow::Result<()> {
        pedal_keyboard((1280., 720.), false)
    }

    #[test]
    fn forge_access_docked_pedal_sound_handoff() -> anyhow::Result<()> {
        pedal_keyboard((1440., 900.), true)?;
        pedal_keyboard((1280., 720.), true)
    }

    #[test]
    fn forge_bypass_owns_space_after_return_and_pointer_in_studio_dispatch() -> anyhow::Result<()> {
        use rune::{AppSpec, Key, KeyEvent, Mods};
        use std::time::{Duration, Instant};
        let (_folder, mut s, track) = instrument()?;
        s.switch(crate::Page::Devices);
        let size = (1440., 900.);
        let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.frame(0.016);
        let enabled = |rt: &Runtime<Studio>| {
            rt.state
                .song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        };
        let space = || Key::Text(" ".into());
        let before = rt.state.song.ctl.undo_stack().undo_len();
        let position = rt.state.song.ctl.telemetry().status.position_samples;
        rt.update(|_, tx| tx.focus("forge-enabled", true));
        rt.frame(0.016);
        for (i, action) in [Some(Key::Enter), Some(space()), None, Some(space())]
            .into_iter()
            .enumerate()
        {
            if let Some(k) = action {
                assert_eq!(rt.presented_focus_key(), Some("forge-enabled"));
                let event = KeyEvent::from(k);
                rt.key(event.clone());
                rt.frame(0.016);
                rt.repeat_key(event.clone());
                rt.key_up(event);
                rt.frame(0.016);
            } else {
                key(&mut rt, Key::Tab);
                assert_ne!(rt.presented_focus_key(), Some("forge-enabled"));
                let (x, y) = rt.find("forge-enabled").unwrap();
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(0.016);
            }
            assert_eq!(rt.presented_focus_key(), Some("forge-enabled"));
            assert_eq!(enabled(&rt), i % 2 == 1);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + i + 1);
            let status = rt.state.song.ctl.telemetry().status;
            assert!(!status.playing);
            assert_eq!(status.position_samples, position);
        }
        let primary = Mods::CMD
            | if cfg!(target_os = "macos") {
                Mods::LOGO
            } else {
                Mods::CTRL
            };
        for (mods, expected) in [(primary, false), (primary | Mods::SHIFT, true)] {
            let event = KeyEvent {
                key: Key::Command('z'),
                mods,
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            assert_eq!(enabled(&rt), expected);
        }
        rt.update(|_, tx| tx.focus("forge-edit", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-edit"));
        key(&mut rt, space());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !rt.state.song.ctl.telemetry().status.playing {
            assert!(
                Instant::now() < deadline,
                "global Space did not start playback"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(enabled(&rt));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 4);
        Ok(())
    }

    fn pedal_keyboard(size: (f32, f32), docked: bool) -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        if docked {
            s.switch(crate::Page::Arrange);
            s.layout.bottom_tab = crate::layout::BottomTab::Devices;
            s.layout.bottom_open = true;
            s.layout.bottom_height_devices = 360.;
        } else {
            s.switch(crate::Page::Devices);
        }
        let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("forge-enabled", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-enabled"));
        for (action, enabled) in [(Key::Enter, false), (Key::Text(" ".into()), true)] {
            let before = rt.state.song.ctl.undo_stack().undo_len();
            assert!(!captured_key(&mut rt, action));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
            let t = rt.state.song.doc().track(track).unwrap();
            assert_eq!(t.native_instrument().unwrap().enabled, enabled);
            let visible = |label: &str| {
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some(label))
            };
            assert_eq!(visible("FORGE BYPASSED"), !enabled);
            assert_eq!(visible("APPLY PATCH / DIRECT MACROS"), enabled);
            let elements = rt.elements();
            let status = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("forge-pedal-status"))
                .unwrap();
            assert_eq!(status.role, "status");
            assert_eq!(status.label, status.text);
            let [x, y, w, h] = status.rect;
            assert!(w > 0. && h > 0. && x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1);
            for parent in elements.iter().filter(|e| {
                !e.exiting
                    && e.clips
                    && status
                        .path
                        .strip_prefix(&e.path)
                        .is_some_and(|tail| tail.starts_with('/'))
            }) {
                let [l, t, pw, ph] = parent.rect;
                assert!(
                    x >= l - 0.5 && y >= t - 0.5 && x + w <= l + pw + 0.5 && y + h <= t + ph + 0.5,
                    "status clipped by {}",
                    parent.path
                );
            }
        }
        rt.update(|_, tx| tx.focus("forge-edit", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-edit"));
        assert!(!captured_key(&mut rt, Key::Enter));
        assert_eq!(rt.presented_focus_key(), Some("forge-tab-Sound"));
        let elements = rt.elements();
        let sound = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("forge-tab-Sound"))
            .unwrap();
        assert!(sound.focusable && sound.focused);
        assert_eq!(sound.role, "radio");
        assert_eq!(sound.label.as_deref(), Some("Sound"));
        assert!(!captured_key(&mut rt, Key::Right));
        if docked {
            assert_eq!(active_control(&rt), "forge-tab-Matrix");
        } else {
            assert_eq!(rt.presented_focus_key(), Some("forge-tab-Matrix"));
        }
        Ok(())
    }

    #[test]
    fn forge_access_matrix_click_then_return_advances_once() -> anyhow::Result<()> {
        use rizz_dsp::forge::params::DESCRIPTORS;
        use rizz_vm::forge::modulation::SOURCES;
        use rune::Key;
        for docked in [false, true] {
            let (_folder, mut s, track) = instrument()?;
            enable_both_history_actions(&mut s, track)?;
            s.switch(if docked {
                crate::Page::Arrange
            } else {
                crate::Page::Devices
            });
            s.layout.bottom_tab = crate::layout::BottomTab::Devices;
            s.layout.bottom_open = true;
            s.layout.bottom_height_devices = 360.;
            let revision = s.song.ctl.document_revision();
            let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
            rt.frame(0.016);
            rt.click("forge-edit");
            rt.frame(0.016);
            rt.click("forge-tab-Matrix");
            rt.frame(0.016);
            if rt.find("forge-matrix-1-depth").is_some() {
                rt.click("forge-matrix-1-route");
                rt.frame(0.016);
            }
            // Slot 1 is free at this point, so the canonical first-free add
            // recreates it.
            rt.click("forge-matrix-add");
            rt.frame(0.016);
            let elements = rt.elements();
            for field in ["source", "via", "dest", "depth"] {
                let id = format!("forge-matrix-1-{field}");
                let help = elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(id.as_str()))
                    .and_then(|e| e.help.as_deref())
                    .unwrap();
                assert!(
                    help.contains(if docked { "Up/Down" } else { "arrows" }),
                    "{id}: {help}"
                );
            }
            for (field, first, second) in [
                ("source", SOURCES[1], SOURCES[2]),
                ("via", SOURCES[0], SOURCES[1]),
                ("dest", DESCRIPTORS[1].key, DESCRIPTORS[2].key),
            ] {
                let id = format!("forge-matrix-1-{field}");
                let value = |rt: &Runtime<Studio>| {
                    rt.state
                        .forge
                        .editor
                        .as_ref()
                        .unwrap()
                        .draft
                        .routes()
                        .iter()
                        .find(|r| r["slot"] == 1)
                        .unwrap()[field]
                        .clone()
                };
                let (x, y) = rt.find(&id).unwrap();
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(0.016);
                assert_eq!(value(&rt), first);
                if docked {
                    assert_eq!(active_control(&rt), id);
                } else {
                    assert_eq!(rt.presented_focus_key(), Some(id.as_str()));
                }
                assert!(!captured_key(&mut rt, Key::Enter));
                assert_eq!(value(&rt), second);
                key(&mut rt, Key::Down);
                assert_eq!(value(&rt), first);
            }
            assert!(captured_key(&mut rt, Key::Text(" ".into())));
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(
                draft.routes().iter().find(|r| r["slot"] == 1).unwrap()["dest"],
                DESCRIPTORS[1].key
            );
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    fn compact_live() -> anyhow::Result<(Folder, Studio, TrackId)> {
        let (folder, mut s, track) = midi_fixture()?;
        s.song.ctl.assign_live_preset(track, "Copper Kite")?;
        s.song.reindex();
        s.layout = Default::default();
        s.paths.local = folder.0.join("profile");
        s.ui_zoom = 1.;
        Ok((folder, s, track))
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_design_dials_reveal_and_edit() -> anyhow::Result<()> {
        use crate::journey::compact::{rect, visible, wheel};
        use rune::Key;
        let sizes = [((1280., 720.), 1.), ((1440., 900.), 1.)]
            .into_iter()
            .chain(crate::journey::compact::WINDOWS);
        for ((size, scale), live) in sizes
            .map(|size| (size, true))
            .chain(crate::journey::compact::WINDOWS.map(|size| (size, false)))
        {
            let (_folder, mut s, track) = if live { compact_live()? } else { instrument()? };
            crate::forge::open_first_editor(&mut s);
            s.switch(crate::Page::Arrange);
            s.layout.bottom_tab = crate::layout::BottomTab::Devices;
            s.layout.bottom_open = true;
            let doc = s.song.doc().clone();
            let depth = s.song.ctl.undo_stack().undo_len();
            let mut rt = crate::journey::compact::mount(s, size, scale);
            settle(&mut rt);
            let [x, y, w, h] = rect(&rt, "forge-viewport");
            if h < 182. {
                assert!(rt.find("forge-enlarge").is_some());
            }
            crate::journey::compact::tab(&mut rt, dock::ROOT);
            for name in ["forge-deep-polyphony", "forge-deep-glide.time"] {
                reach(&mut rt, name);
                visible(&rt, name);
                key(&mut rt, Key::Enter);
                settle(&mut rt);
                visible(&rt, &name.replace("forge-deep-", "forge-entry-"));
                key(&mut rt, Key::Escape);
                settle(&mut rt);
                assert_eq!(active_control(&rt), name);
            }
            key(&mut rt, Key::Home);
            settle(&mut rt);
            wheel(&mut rt, x + w - 30., y + h - 12., 0., 260.);
            for (field, delta) in [("polyphony", 40.), ("glide.time", -40.)] {
                let name = format!("forge-deep-{field}");
                let [_, top, _, height] = rect(&rt, &name);
                wheel(
                    &mut rt,
                    x + w - 30.,
                    y + h - 12.,
                    0.,
                    y + (h - height) / 2. - top,
                );
                let initial = draft_value(&mut rt, field);
                let (x, y) = visible(&rt, &name);
                rt.pointer_down(x, y);
                rt.pointer_move(x, y + delta);
                rt.pointer_up(x, y + delta);
                settle(&mut rt);
                let edited = draft_value(&mut rt, field);
                assert_ne!(edited, initial, "{field}");
                assert_eq!(active_control(&rt), name);
                key(&mut rt, Key::Enter);
                settle(&mut rt);
                visible(&rt, &format!("forge-entry-{field}"));
                key(&mut rt, Key::Escape);
                settle(&mut rt);
                assert_eq!(draft_value(&mut rt, field), edited);
                assert_eq!(active_control(&rt), name);
                key(&mut rt, Key::Down);
                assert_ne!(draft_value(&mut rt, field), edited);
            }
            reach(&mut rt, "forge-apply");
            key(&mut rt, Key::Enter);
            if !live {
                assert_eq!(wait(&mut rt.state)?, track);
            }
            assert_ne!(
                doc.track(track).unwrap().native_instrument(),
                rt.state
                    .song
                    .doc()
                    .track(track)
                    .unwrap()
                    .native_instrument()
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert!(rt.state.song.ctl.undo()?);
            assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_compose_forge_actions() -> anyhow::Result<()> {
        use crate::journey::compact::{WINDOWS, press, rect, visible, wheel};
        for (size, scale) in WINDOWS {
            for (keyboard, apply) in [(true, true), (false, false), (false, true), (true, false)] {
                let (_folder, mut s, track) = compact_live()?;
                crate::workspace::capture_eq(&mut s);
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                draft.set_plain("glide.time", 0.42).unwrap();
                let doc = s.song.doc().clone();
                let depth = s.song.ctl.undo_stack().undo_len();
                let mut rt = crate::journey::compact::mount(s, size, scale);
                settle(&mut rt);
                if keyboard {
                    crate::journey::compact::tab(&mut rt, dock::ROOT);
                    key(&mut rt, rune::Key::End);
                    settle(&mut rt);
                    visible(&rt, &active_control(&rt));
                }
                let activate = |rt: &mut Runtime<Studio>, name: &str, dx: f32, dy: f32| {
                    if keyboard {
                        key(rt, rune::Key::Home);
                        reach(rt, name);
                        visible(rt, name);
                        key(rt, rune::Key::Enter);
                    } else {
                        let [x, y, _, h] = rect(rt, "compose-pane-forge");
                        // Scroll up over the keyboard strip, down over the mode bar.
                        wheel(rt, x + 8., y + if dy > 0. { h - 10. } else { 12. }, 0., dy);
                        wheel(rt, x + 8., y + 12., dx, 0.);
                        if size.0 < 1000. {
                            let (split, mid) = visible(rt, "compose-divider");
                            wheel(rt, split, mid, dx, 0.);
                        }
                        press(rt, name);
                    }
                    settle(rt);
                };
                for open in [true, false] {
                    activate(&mut rt, "forge-keybed-toggle", 420., -420.);
                    assert_eq!(
                        rt.state
                            .forge
                            .editor
                            .as_ref()
                            .unwrap()
                            .keybed
                            .expanded(false),
                        open
                    );
                }
                if apply {
                    activate(&mut rt, "forge-apply", -420., 420.);
                    assert_ne!(
                        doc.track(track).unwrap().native_instrument(),
                        rt.state
                            .song
                            .doc()
                            .track(track)
                            .unwrap()
                            .native_instrument()
                    );
                    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                    assert!(rt.state.song.ctl.undo()?);
                } else {
                    activate(&mut rt, "forge-cancel", -420., 420.);
                    assert!(rt.state.forge.editor.is_none());
                }
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            }
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_compose_high_eq_bands() -> anyhow::Result<()> {
        use crate::journey::compact::{WINDOWS, rect, visible, wheel};
        for (size, scale) in WINDOWS {
            for i in [7, 8] {
                let (_folder, mut s, track) = compact_live()?;
                s.song.ctl.insert_builtin(
                    rizz_core::edit::DeviceTarget::Track(track),
                    0,
                    rizz_core::BuiltinKind::Equalizer,
                )?;
                crate::workspace::capture_eq(&mut s);
                let doc = s.song.doc().clone();
                let depth = s.song.ctl.undo_stack().undo_len();
                let mut rt = crate::journey::compact::mount(s, size, scale);
                settle(&mut rt);
                let suffix = format!("-surface-handle-{i}");
                let name = rt
                    .elements()
                    .into_iter()
                    .filter_map(|e| e.key)
                    .find(|k| k.ends_with(&suffix))
                    .expect("high EQ band");
                // Return from the far end of a split wider than the screen.
                if scale > 1. {
                    let (split, mid) = visible(&rt, "compose-divider");
                    wheel(&mut rt, split, mid, -420., 0.);
                }
                let band = rt
                    .elements()
                    .into_iter()
                    .filter_map(|e| e.key)
                    .find(|k| {
                        k.starts_with("wui-eq-")
                            && k.contains("-band-")
                            && k.ends_with(&format!(":{}", i - 1))
                    })
                    .unwrap();
                crate::journey::compact::tab(&mut rt, &band);
                key(&mut rt, rune::Key::Enter);
                settle(&mut rt);
                visible(
                    &rt,
                    &format!("wui-eq-entry-{}", band.split_once("-band-").unwrap().1),
                );
                key(&mut rt, rune::Key::Escape);
                settle(&mut rt);
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                crate::journey::compact::tab(&mut rt, &band);
                key(&mut rt, rune::Key::Left);
                let slot = &rt.state.song.doc().track(track).unwrap().devices()[0];
                assert!(slot.params().get(&format!("band{i}_freq_hz")).is_some());
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                assert!(rt.state.song.ctl.undo()?);
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                crate::eq_panel::prepare_capture(&mut rt.state);
                settle(&mut rt);
                let [_, top, _, _] = rect(&rt, "eq-panel");
                wheel(&mut rt, 120., top + 52., 0., 520.);
                wheel(&mut rt, 120., top + 52., -520., 0.);
                wheel(&mut rt, 120., top + 52., 0., -70.);
                let (x, y) = visible(&rt, &name);
                rt.pointer_down(x, y);
                rt.pointer_move(x - 20., y - 8.);
                rt.pointer_up(x - 20., y - 8.);
                settle(&mut rt);
                let slot = &rt.state.song.doc().track(track).unwrap().devices()[0];
                assert!(slot.params().get(&format!("band{i}_freq_hz")).is_some());
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                assert!(rt.state.song.ctl.undo()?);
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
            }
        }
        Ok(())
    }

    #[test]
    fn docked_voice_entry_owns_navigation_and_returns_to_glide() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, _) = instrument()?;
        s.switch(crate::Page::Arrange);
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("forge-edit");
        rt.frame(0.016);
        let knob = "forge-deep-glide.time";
        let input = "forge-entry-glide.time";
        reach(&mut rt, knob);
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(input));
        key(&mut rt, Key::Text("1.4".into()));
        key(&mut rt, Key::Left);
        key(&mut rt, Key::End);
        key(&mut rt, Key::Text("2 s".into()));
        assert_eq!(rt.presented_focus_key(), Some(input));
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        assert_eq!(active_control(&rt), knob);
        assert!(rt.state.forge.controls.entry.is_none());
        let after = draft_value(&mut rt, "glide.time").parse::<f64>()?;
        assert!((after - 0.71).abs() < 1e-6, "{after}");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        key(&mut rt, Key::Text("0".into()));
        key(&mut rt, Key::Escape);
        settle(&mut rt);
        assert_eq!(active_control(&rt), knob);
        assert_eq!(draft_value(&mut rt, "glide.time").parse::<f64>()?, after);
        Ok(())
    }

    #[test]
    fn forge_access_wheel_retargets_docked_keys_and_resize_anchor() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        s.switch(crate::Page::Arrange);
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("forge-edit");
        rt.frame(0.016);
        reach(&mut rt, "forge-deep-next-group");
        key(&mut rt, Key::Enter);
        reach(&mut rt, "forge-deep-osc1.pos");
        let read = |rt: &Runtime<Studio>, k: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .value(k)
                .unwrap()
                .as_f64()
                .unwrap()
        };
        let pos = read(&rt, "osc1.pos");
        let before = read(&rt, "osc1.level");
        let level = "forge-deep-osc1.level";
        let (x, y) = rt.find(level).unwrap();
        let delta = if before > 0.5 { -0.01 } else { 0.01 };
        // Runtime::wheel scrolls directly, bypassing the knob's on_wheel handler.
        let dy = if delta < 0. { 40. } else { -40. };
        rt.wheel_event(rune::WheelEvent::new(0., dy).at(x, y));
        rt.frame(0.016);
        assert_eq!(active_control(&rt), level, "after wheel");
        assert!((read(&rt, "osc1.level") - before - delta).abs() < 1e-6);
        rt.set_viewport((1000., 620.), 1.);
        rt.frame(0.5);
        settle(&mut rt);
        assert!(rt.find("forge-enlarge").is_none());
        assert_eq!(rt.state.forge.dock_cursor.as_deref(), Some(level));
        assert_eq!(active_control(&rt), level, "after resize");
        key(&mut rt, if delta < 0. { Key::Down } else { Key::Up });
        assert!((read(&rt, "osc1.level") - before - 2. * delta).abs() < 1e-6);
        key(&mut rt, Key::Delete);
        assert!((read(&rt, "osc1.level") - 0.5).abs() < 1e-6);
        assert_eq!(read(&rt, "osc1.pos"), pos);
        Ok(())
    }

    #[test]
    fn docked_editor_keeps_one_arrangement_stop_and_keyboard_edits_all_pages() -> anyhow::Result<()>
    {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        let preset = presets::ALL.iter().find(|p| p.has_macros()).unwrap();
        assert!(select_for_editor(&mut s, track, preset.name));
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        let mut budget = FocusBudget::default();
        rt.frame(0.016);
        rt.frame(0.5);
        budget.record("Sound", &rt);
        assert_eq!(active_control(&rt), "forge-tab-Sound");
        check_dock_handoff(&mut rt);
        reach(&mut rt, "forge-deep-next-group");
        key(&mut rt, Key::Enter);
        key(&mut rt, Key::End);
        let last = active_control(&rt);
        assert!(last.starts_with("forge-deep-osc1."), "{last}");
        key(&mut rt, Key::PageDown);
        assert_ne!(active_control(&rt), last);
        key(&mut rt, Key::PageUp);
        assert_eq!(active_control(&rt), last);
        rt.set_viewport((911., 512.), 1.5);
        rt.frame(0.5);
        // The resize reveal is issued from the viewport's layout callback,
        // so it applies on the commit after the resize commit — in real use
        // one frame later, imperceptibly. Let the harness settle the same
        // cascade before asserting visibility.
        rt.frame(0.016);
        budget.record("Sound after resize", &rt);
        assert_eq!(active_control(&rt), last);
        reach(&mut rt, "forge-tab-Matrix");
        key(&mut rt, Key::Enter);
        budget.record("Matrix", &rt);
        key(&mut rt, Key::PageUp);
        // The cohesive matrix adds routes at the first free slot through one
        // stable add key; removal keys stay per-slot.
        let free = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .first_free_route_slot()
            .unwrap();
        let add_key = "forge-matrix-add".to_owned();
        let route_key = format!("forge-matrix-{free}-route");
        let depth_key = format!("forge-matrix-{free}-depth");
        let depth_plain = format!("matrix.{free}.depth");
        reach(&mut rt, &add_key);
        let draft = move |rt: &Runtime<Studio>| {
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .plain(&depth_plain)
        };
        key(&mut rt, Key::Enter);
        reach(&mut rt, &depth_key);
        budget.record("Matrix with added route", &rt);
        assert_eq!(draft(&rt), Some(0.));
        key(&mut rt, Key::Down);
        assert!((draft(&rt).unwrap() + 0.01).abs() < 1e-6);
        key(&mut rt, Key::Delete);
        assert_eq!(draft(&rt), Some(0.));
        reach(&mut rt, &route_key);
        key(&mut rt, Key::Enter);
        assert!(rt.find(&depth_key).is_none());
        reach(&mut rt, "forge-tab-Perform");
        key(&mut rt, Key::Enter);
        reach(&mut rt, "forge-rate-1/8T");
        key(&mut rt, Key::Enter);
        reach(&mut rt, "forge-perform-filter1.drive-+");
        key(&mut rt, Key::Enter);
        budget.record("Perform", &rt);
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(editor.draft.value("lfo1.sync").unwrap(), "1/8T");
        assert!(editor.draft.shaper_requested());
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        reach(&mut rt, "forge-apply");
        key(&mut rt, Key::Enter);
        assert!(rt.state.song.ctl.forge_edit_active());
        budget.record("Print pending", &rt);
        assert_eq!(wait(&mut rt.state)?, track);
        assert_eq!(rt.state.song.ctl.document_revision(), revision + 1);
        budget.check();
        Ok(())
    }

    #[test]
    fn short_dock_exposes_zoom_and_keyboard_cancel_without_a_print() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 150.;
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(s, crate::view, (911., 512.), Env::new(true, 1.5));
        let mut budget = FocusBudget::default();
        rt.frame(0.016);
        rt.click("forge-edit");
        rt.frame(0.016);
        budget.record("Short dock", &rt);
        key(&mut rt, Key::End);
        assert_eq!(active_control(&rt), "forge-enlarge");
        check_dock_handoff(&mut rt);
        key(&mut rt, Key::Left);
        assert_eq!(active_control(&rt), "forge-cancel");
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("forge-edit"));
        assert!(rt.state.forge.editor.is_none());
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        budget.check();
        Ok(())
    }

    #[test]
    fn narrow_pedal_handoff_keeps_the_next_filter_knob_visible() -> anyhow::Result<()> {
        let (_folder, mut s, _) = instrument()?;
        s.switch(crate::Page::Arrange);
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 400.;
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| crate::forge::view(s, 410., 400.),
            (410., 400.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        settle(&mut rt);
        let (x, y) = rt.find("forge-cutoff").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 12.);
        rt.frame(0.016);
        rt.pointer_up(x, y - 12.);
        rt.frame(0.016);
        settle(&mut rt);
        assert_eq!(active_control(&rt), "forge-deep-filter1.cutoff");
        key(&mut rt, rune::Key::Right);
        settle(&mut rt);
        assert!(rt.find("forge-enlarge").is_none());
        assert_eq!(active_control(&rt), "forge-deep-filter1.resonance");
        let before = draft_value(&mut rt, "filter1.resonance");
        key(&mut rt, rune::Key::Up);
        assert_ne!(draft_value(&mut rt, "filter1.resonance"), before);
        Ok(())
    }

    #[test]
    fn forge_pedal_keeps_controls_inside_narrow_and_short_inspectors() -> anyhow::Result<()> {
        let (_folder, s, _) = instrument()?;
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| {
                let (w, h) = cx.window_size();
                fx::view(s, w, h)
            },
            (911., 512.),
            Env::new(true, 1.5),
        );
        for (w, h, scale, full) in [
            (911., 512., 1.5, true),
            (1093., 614., 1.25, true),
            (900., 360., 1., true),
            (911., 114., 1.5, false),
        ] {
            rt.set_viewport((w, h), scale);
            rt.frame(0.016);
            rt.frame(0.5);
            let elements = rt.elements();
            let rect = |key: &str| {
                // Runtime rectangles are origins plus extents in view points.
                let [x, y, width, height] = elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} missing at {w}×{h}"))
                    .rect;
                [x, y, x + width, y + height]
            };
            let [x, y, right, bottom] = rect("forge-pedal");
            let mut visible = vec!["forge-edit".to_owned(), "forge-enabled".to_owned()];
            if full {
                visible.push("forge-cutoff".to_owned());
                visible.extend((1..=8).map(|n| format!("forge-macro-{n}")));
            } else {
                visible.push("forge-show-rack".to_owned());
                assert!(rt.find("forge-cutoff").is_none());
                assert!(rt.find("forge-macro-1").is_none());
            }
            for (i, key) in visible.iter().enumerate() {
                let [l, t, r, b] = rect(key);
                assert!(
                    l >= x - 0.5
                        && r <= right + 0.5
                        && t >= y - 0.5
                        && b <= bottom + 0.5
                        && r - l >= 20.
                        && b - t >= 20.,
                    "{key} {:?} outside {:?} at {w}×{h}",
                    rect(key),
                    rect("forge-pedal")
                );
                for other in &visible[..i] {
                    let [x0, y0, x1, y1] = rect(other);
                    assert!(
                        x1 <= l || r <= x0 || y1 <= t || b <= y0,
                        "{key} overlaps {other} at {w}×{h}"
                    );
                }
            }
        }
        rt.click("forge-edit");
        rt.frame(0.016);
        assert!(rt.find("forge-cancel").is_some());
        Ok(())
    }

    #[test]
    fn editor_keyboard_roves_and_keeps_the_descriptor_through_reflow() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, _) = instrument()?;
        s.switch(crate::Page::Devices);
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 900., s.layout.bottom_height_devices),
            (900., 360.),
            Env::new(true, 1.5),
        );
        rt.click("forge-edit");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-tab-Sound"));
        key(&mut rt, Key::Right);
        assert_eq!(rt.presented_focus_key(), Some("forge-tab-Matrix"));
        key(&mut rt, Key::Left);
        key(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("forge-audition"));
        key(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("forge-cancel"));
        // Clean draft: Apply is disabled. Choose Osc 1 and tab into the grid.
        for expected in ["forge-deep-prev-group", "forge-deep-next-group"] {
            key(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some(expected));
        }
        // Paging mechanics are exercised on a Steps group: oscillator, filter
        // and envelope groups are cohesive sections now (no pages), while the
        // 64-descriptor step grid keeps the roving/paging contract honest.
        rt.update(|s, _| s.forge.controls.group = 12);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-deep-next-page").is_some());
        // Land on the anchor knob before roving: the grid's single focusable
        // slider is the anchor, wherever the chrome walk left focus.
        for _ in 0..12 {
            if rt.elements().into_iter().any(|e| {
                e.focused
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("forge-deep-lfo1.step"))
            }) {
                break;
            }
            key(&mut rt, Key::Tab);
        }
        let descriptors: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.role == "slider")
            .collect();
        assert_eq!(descriptors.len(), 8);
        assert_eq!(descriptors.iter().filter(|e| e.focusable).count(), 1);
        let eighth = descriptors[7].key.clone().unwrap();
        drop(descriptors);
        for _ in 0..7 {
            key(&mut rt, Key::PageDown);
        }
        assert_eq!(rt.presented_focus_key(), Some(eighth.as_str()));
        key(&mut rt, Key::PageDown);
        assert!(rt.find(&eighth).is_none());
        key(&mut rt, Key::PageUp);
        assert_eq!(rt.presented_focus_key(), Some(eighth.as_str()));
        for height in [185., 360., 114.] {
            rt.state.layout.bottom_height_devices = height;
            rt.invalidate();
            rt.frame(0.016);
            assert!(rt.find("forge-enlarge").is_none());
            assert!(rt.find(&eighth).is_some());
            assert!(
                rt.elements()
                    .into_iter()
                    .any(|e| e.key.as_deref() == Some(eighth.as_str()) && e.focusable)
            );
            assert!(rt.elements().into_iter().filter(|e| e.focusable).count() <= 8);
        }
        assert!(rt.find("forge-viewport").is_some());
        assert!(!rt.state.forge.editor.as_ref().unwrap().dirty());
        Ok(())
    }

    #[test]
    fn editor_batches_browser_and_panel_edits_and_retains_failed_apply() -> anyhow::Result<()> {
        let (folder, s, track) = instrument()?;
        let before = s.song.doc().clone();
        let rev = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 900., 360.),
            (900., 360.),
            Env::new(true, 1.),
        );
        rt.click("forge-edit");
        rt.click("forge-tab-Matrix");
        // The cohesive matrix adds routes at the first free slot rather than
        // paging to a chosen one; derive the key from live draft state.
        let free = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .first_free_route_slot()
            .unwrap();
        let _ = free;
        rt.click("forge-matrix-add");
        assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());
        let matrix = rt.state.forge.editor.as_ref().unwrap().draft.request();
        crate::browser_forge::apply(&mut rt.state, presets::ALL[1].name, 0);
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.request(),
            matrix
        );
        assert!(super::super::pending(&rt.state));
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-edit"));
        assert!(rt.state.forge.editor.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("forge-edit");
        rt.click("forge-tab-Matrix");
        let p = presets::ALL.iter().find(|p| p.has_macros()).unwrap();
        crate::browser_forge::apply(&mut rt.state, p.name, 0);
        // This test calls the browser directly, outside Rune's input dispatch.
        rt.invalidate();
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-tab-Sound"));
        rt.click("forge-tab-Perform");
        rt.click("forge-rate-1/8T");
        rt.click("forge-perform-filter1.drive-+");
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .shaper_requested()
        );
        rt.click("forge-unlink");
        let request = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .request()
            .unwrap();
        assert!(request.replace && request.grit.is_none());
        assert_eq!(request.body["set"]["lfo1.sync"], "1/8T");
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert_eq!(rt.state.song.ctl.document_revision(), rev);
        let media = before.track(track).unwrap().clips()[0].media();
        let file = PathBuf::from(before.media().get(&media).unwrap().path_absolute());
        let moved = folder.0.join("missing.wav");
        fs::rename(&file, &moved)?;
        rt.click("forge-apply");
        assert!(rt.state.song.ctl.forge_edit_active());
        let failure = wait(&mut rt.state).unwrap_err();
        assert_eq!(retry_key(&rt.state), "forge-apply");
        assert!(
            failure.to_string().contains("Verify Forge source"),
            "{failure}"
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.request(),
            Some(request)
        );
        fs::rename(moved, file)?;
        rt.invalidate();
        rt.frame(0.016);
        rt.click("forge-apply");
        assert_eq!(wait(&mut rt.state)?, track);
        assert!(rt.state.forge.editor.is_none());
        assert_eq!(rt.state.song.ctl.document_revision(), rev + 1);
        rt.state.song.reindex();
        rt.invalidate();
        rt.frame(0.016);
        rt.click("forge-edit");
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        edit(&mut rt.state, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.123))
        });
        assert!(rt.state.song.ctl.undo()?);
        assert!(rt.state.song.ctl.undo()?);
        assert!(
            rt.state
                .song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .is_none()
        );
        rt.state.song.reindex();
        rt.frame(0.016);
        apply(&mut rt.state, target);
        assert_eq!(retry_key(&rt.state), "forge-cancel");
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert!(rt.find("forge-cancel").is_some());
        rt.click("forge-cancel");
        assert!(!super::super::pending(&rt.state));
        Ok(())
    }

    fn send(rt: &mut Runtime<Studio>, key: rune::Key) {
        rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }

    fn focused(rt: &Runtime<Studio>) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    }

    fn perform_editor() -> anyhow::Result<(Folder, Runtime<Studio>, Target)> {
        let (folder, mut s, track) = instrument()?;
        let doc = s.song.doc().clone();
        let target = Target {
            track,
            slot: doc.track(track).unwrap().native_instrument().unwrap().id,
            revision: s.song.ctl.document_revision(),
        };
        open(&mut s, target, None);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        settle(&mut rt);
        rt.click("forge-tab-Perform");
        settle(&mut rt);
        Ok((folder, rt, target))
    }

    #[test]
    fn ensemble_browses_compares_and_unloads_only_untouched_drafts() -> anyhow::Result<()> {
        let (_folder, mut rt, target) = perform_editor()?;
        let doc = rt.state.song.doc().clone();
        let original = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .patch()
            .clone();
        rt.click("forge-ensemble");
        settle(&mut rt);
        assert_eq!(active_control(&rt), "forge-ensemble-next");
        key(&mut rt, rune::Key::Enter);
        settle(&mut rt);
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(e.draft.patch(), &original);
        assert!(!e.dirty());
        assert!(rt.find("forge-ensemble-study").is_some());
        reach(&mut rt, "forge-ensemble-load");
        key(&mut rt, rune::Key::Enter);
        settle(&mut rt);
        assert_eq!(active_control(&rt), "forge-ensemble-unload");
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(e.draft.name(), "Lantern Field Pad");
        let pad = e.draft.request().unwrap();
        assert_eq!(pad.target, target);
        rt.click("forge-compare");
        settle(&mut rt);
        let e = rt.state.forge.editor.as_mut().unwrap();
        assert!(e.compare.comparing());
        assert_eq!(e.compare.preview(&e.draft).unwrap().patch(), &original);
        rt.click("forge-compare-restore");
        settle(&mut rt);
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.request(),
            Some(pad)
        );
        rt.click("forge-ensemble-unload");
        settle(&mut rt);
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(e.draft.patch(), &original);
        assert!(!e.dirty());
        for button in ["forge-ensemble-prev", "forge-ensemble-load"] {
            rt.click(button);
            settle(&mut rt);
        }
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.name(),
            "Hush Felt Keys"
        );
        // This edit originates outside a Rune handler. Invalidate the view
        // through the runtime before inspecting the mounted example controls.
        let revision = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .edit_revision();
        rt.update(|s, _| edit(s, target, |d| d.set_plain("osc1.pos", 0.75)));
        assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
        assert_ne!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .edit_revision(),
            revision
        );
        settle(&mut rt);
        assert!(rt.find("forge-ensemble-unload").is_none());
        for button in ["forge-ensemble-next", "forge-ensemble-load"] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|el| el.key.as_deref() == Some(button) && el.disabled)
            );
        }
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.forge_edit_active());

        apply(&mut rt.state, target);
        assert_eq!(wait(&mut rt.state)?, target.track);
        rt.state.song.reindex();
        let slot = rt
            .state
            .song
            .doc()
            .track(target.track)
            .unwrap()
            .native_instrument()
            .unwrap();
        assert_eq!(slot.id, target.slot);
        let saved: serde_json::Value = serde_json::from_str(&slot.patch_json)?;
        assert!(saved.get("preset").is_none());
        assert_eq!(saved["set"]["osc1.pos"], 0.75);
        assert_eq!(saved["set"]["matrix.1.depth"], 0.67);
        assert!(rt.state.song.ctl.undo()?);
        rt.state.song.reindex();
        assert_eq!(
            rt.state
                .song
                .doc()
                .track(target.track)
                .unwrap()
                .native_instrument(),
            doc.track(target.track).unwrap().native_instrument()
        );
        Ok(())
    }

    #[test]
    fn perform_stages_a_named_draft_and_guards_it_until_cancel() -> anyhow::Result<()> {
        let (_folder, mut rt, target) = perform_editor()?;
        let doc = rt.state.song.doc().clone();
        let original = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .patch()
            .clone();
        rt.click("forge-example-voicing");
        settle(&mut rt);
        assert!(!rt.state.forge.editor.as_ref().unwrap().dirty());
        reach(&mut rt, "forge-example-keys");
        key(&mut rt, rune::Key::Enter);
        settle(&mut rt);
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(e.draft.name(), "Glass Velocity Keys");
        assert_eq!(e.draft.original(), &original);
        assert_eq!(e.draft.target(), target);
        assert!((e.draft.plain("filter1.cutoff").unwrap() - 2200.).abs() < 0.01);
        assert_eq!(e.draft.routes().len(), 4);
        assert!(e.dirty() && !e.submitted);
        assert!(rt.find("forge-example-no-bank").is_some());
        assert!(rt.find("forge-perform-filter1.drive-+").is_none());
        for button in [
            "forge-example-voicing",
            "forge-example-bass",
            "forge-example-pad",
        ] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|el| el.key.as_deref() == Some(button) && el.disabled)
            );
        }
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        rt.click("forge-cancel");
        settle(&mut rt);
        assert!(rt.state.forge.editor.is_none());
        assert_eq!(rt.state.song.ctl.document_revision(), target.revision);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn changed_control_restore_keeps_other_edits_and_discloses_explicit_depth() -> anyhow::Result<()>
    {
        let (_folder, mut s, track) = instrument()?;
        let doc = s.song.doc().clone();
        let target = Target {
            track,
            slot: doc.track(track).unwrap().native_instrument().unwrap().id,
            revision: s.song.ctl.document_revision(),
        };
        open(&mut s, target, None);
        let depth = "matrix.1.depth";
        let applied = s.forge.editor.as_ref().unwrap().draft.patch().clone();
        assert!(applied["set"].get(depth).is_none());
        let original_depth = s.forge.editor.as_ref().unwrap().draft.value(depth).unwrap();
        edit(&mut s, target, |d| {
            d.set_plain("filter1.cutoff", 8000.)?;
            d.set_plain("osc1.pos", 0.72)?;
            d.set_plain(depth, -0.125)
        });
        assert!(s.notice.is_empty(), "{}", s.notice);
        let mut expected = s.forge.editor.as_ref().unwrap().draft.patch().clone();
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        settle(&mut rt);
        for (button, key, focus) in [
            ("forge-change-next", "osc1.pos", "forge-deep-osc1.pos"),
            ("forge-change-prev", depth, "forge-matrix-1-depth"),
            (
                "forge-change-next",
                "filter1.cutoff",
                "forge-deep-filter1.cutoff",
            ),
        ] {
            rt.click(button);
            settle(&mut rt);
            assert_eq!(active_control(&rt), focus);
            let revision = rt
                .state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .edit_revision();
            rt.click("forge-change-restore");
            settle(&mut rt);
            assert_eq!(active_control(&rt), focus);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            expected["set"][key] = if key == depth {
                assert!(rt.state.notice.contains("explicit setting"));
                original_depth.clone()
            } else {
                applied["set"][key].clone()
            };
            assert_eq!(draft.edit_revision(), revision + 1);
            assert_eq!(draft.patch(), &expected);
            assert_eq!(draft.original(), &applied);
            assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        }
        assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());
        assert!(rt.find("forge-restore-residue").is_some());
        assert!(rt.find("forge-change-restore").is_none());

        // Inactive Voice lanes remain inspectable but never acquire a write
        // path through the changed-control toolbar.
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.cancel();
                d.set_plain("glide.time", 0.)?;
                let trigger = if d.value("glide.trigger") == Some("legato".into()) {
                    "always"
                } else {
                    "legato"
                };
                d.set("glide.trigger", trigger.into())
            });
            assert!(s.notice.is_empty(), "{}", s.notice);
        });
        settle(&mut rt);
        rt.click("forge-change-prev");
        settle(&mut rt);
        assert_eq!(active_control(&rt), "forge-deep-glide.trigger");
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.disabled
            && el.key.as_deref() == Some("forge-change-restore")));
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    fn route_editor(folder: &rizzdaw_cli::Staging) -> anyhow::Result<(Runtime<Studio>, Target)> {
        let path = Controller::create(&folder.path().join("RouteRestore.rizz"))?;
        let mut score = Score::load(&path, true)?;
        let id = score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        s.select_track(
            s.song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == id)
                .unwrap(),
        );
        crate::forge::open_first_editor_matrix(&mut s);
        let target = s.forge.editor.as_ref().unwrap().draft.target();
        assert_eq!(target.track, id);
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| crate::forge::view(s, 960., 840.),
            (960., 840.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        Ok((rt, target))
    }

    #[test]
    fn modulation_from_shape_adds_at_zero_and_edits_only_the_amount() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, target) = route_editor(&folder)?;
        let doc = rt.state.song.doc().clone();
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let base = draft.value("osc2.level").unwrap();
        let revision = draft.edit_revision();
        let slot = draft.first_free_route_slot().unwrap();
        for control in ["instrument-shape", "forge-env-select-2", "forge-tab-Matrix"] {
            rt.click(control);
            settle(&mut rt);
        }
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.key.as_deref() == Some("forge-routing-source")
            && el.text.as_deref() == Some("Envelope 2 → Targets")));
        assert_eq!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .edit_revision(),
            revision
        );
        rt.click("forge-target-osc2.level");
        settle(&mut rt);
        let focus = format!("forge-matrix-{slot}-depth");
        assert_eq!(rt.presented_focus_key(), Some(focus.as_str()));
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), revision + 1);
        let route = draft.routes_from("env2")[0];
        assert_eq!(
            (route.slot, route.destination, route.depth, route.via),
            (slot, "osc2.level", 0., None)
        );
        key(&mut rt, rune::Key::Down);
        settle(&mut rt);
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.key.as_deref() == Some("forge-amount-osc2.level")
            && el.text.as_deref() == Some("-1.0%")));
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.value("osc2.level"), Some(base));
        assert_eq!(draft.target(), target);
        assert_eq!(draft.routes_from("env2")[0].base_depth, 0.);
        rt.click("forge-cancel");
        settle(&mut rt);
        assert!(rt.state.forge.editor.is_none());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), target.revision);
        Ok(())
    }

    #[test]
    fn modulation_sources_reveal_existing_via_and_override_without_rewriting() -> anyhow::Result<()>
    {
        use rizz_vm::forge::modulation::{RouteField, SOURCES, destinations};
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, target) = route_editor(&folder)?;
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.set_route_field(1, RouteField::Via, Some("wheel"))?;
                d.set_plain("matrix.1.depth", -0.125)
            })
        });
        settle(&mut rt);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let revision = draft.edit_revision();
        let patch = draft.patch().clone();
        for source in SOURCES {
            assert!(rt.find(&format!("forge-source-{source}")).is_some());
        }
        let mut right = 0.;
        for d in destinations() {
            let [x, _, width, _] = rt.presented(&format!("forge-target-{}", d.key)).unwrap().0;
            assert!(x >= right && x + width <= 960.);
            right = x + width;
        }
        rt.click("forge-source-macro8");
        settle(&mut rt);
        key(&mut rt, rune::Key::Right);
        assert_eq!(rt.presented_focus_key(), Some("forge-source-velocity"));
        rt.click("forge-source-lfo1");
        settle(&mut rt);
        assert!(rt.elements().iter().any(|el| {
            !el.exiting
                && el.key.as_deref() == Some("forge-target-filter1.cutoff")
                && el.label.as_deref().is_some_and(|label| {
                    label.contains("via Mod wheel") && label.contains("-12.5%")
                })
        }));
        rt.click("forge-target-filter1.cutoff");
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("forge-matrix-1-depth"));
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), revision);
        assert_eq!(draft.patch(), &patch);
        Ok(())
    }

    #[test]
    fn route_restore_obeys_an_applied_matrix_depth_lane() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, target) = route_editor(&folder)?;
        rt.click("forge-depth-1-write");
        rt.frame(0.016);
        let doc = rt.state.song.doc().clone();
        let bank =
            rizz_engine::forge_node::lanes::Lanes::read(doc.track(target.track).unwrap()).unwrap();
        assert_eq!(bank.lanes[0].target, "forge.matrix.1.depth");
        // Seed a conflict directly: ordinary Matrix edits already refuse to
        // retarget a slot with automation. Restore cannot provide a bypass.
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.set_route_field(
                    1,
                    rizz_vm::forge::modulation::RouteField::Source,
                    Some("env1"),
                )
            })
        });
        settle(&mut rt);
        let request = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .request()
            .unwrap();
        rt.click("forge-change-next");
        settle(&mut rt);
        assert!(rt.elements().iter().any(|el| {
            !el.exiting
                && el.disabled
                && el.key.as_deref() == Some("forge-change-restore")
                && el
                    .label
                    .as_deref()
                    .is_some_and(|l| l.contains("Clear Matrix 1 depth automation"))
        }));
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.request(),
            Some(request)
        );
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn compare_then_restore_one_route_preserves_depth_and_publishes_only_on_apply()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, target) = route_editor(&folder)?;
        let id = target.track;
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("forge-matrix-1-source");
        rt.frame(0.016);
        rt.click("forge-matrix-1-via");
        rt.frame(0.016);
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.set_plain("matrix.1.depth", -0.125)?;
                d.set_route_present(2, true)
            })
        });
        settle(&mut rt);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let mut expected = draft.patch().clone();
        let revision = draft.edit_revision();
        let applied = draft.original().clone();
        assert_eq!(expected["route"][0]["source"], "lfo2");
        assert_eq!(expected["route"][0]["via"], "lfo1");
        rt.click("forge-compare");
        settle(&mut rt);
        let detail = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-compare-route-1"))
            .and_then(|e| e.label)
            .unwrap();
        assert!(detail.contains("loaded lfo1 → filter1.cutoff"), "{detail}");
        assert!(detail.contains("draft lfo2 via lfo1"), "{detail}");
        rt.click("forge-change-next");
        settle(&mut rt);
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert!(!e.compare.comparing());
        assert_eq!(e.draft.edit_revision(), revision);
        assert_eq!(e.draft.patch(), &expected);
        assert_eq!(rt.presented_focus_key(), Some("forge-matrix-1-dest"));
        // Re-entering inspection with an existing selection must lock the
        // restore action, even though the draft revision is unchanged.
        rt.click("forge-compare");
        settle(&mut rt);
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.disabled
            && el.key.as_deref() == Some("forge-change-restore")));
        rt.click("forge-compare-restore");
        settle(&mut rt);
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.patch(),
            &expected
        );
        rt.click("forge-change-restore");
        settle(&mut rt);
        expected["route"][0] = applied["route"][0].clone();
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.patch(), &expected);
        assert_eq!(draft.original(), &applied);
        assert_eq!(draft.edit_revision(), revision + 1);
        assert_eq!(draft.plain("matrix.1.depth"), Some(-0.125));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        rt.click("forge-apply");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let slot = rt
            .state
            .song
            .doc()
            .track(id)
            .unwrap()
            .native_instrument()
            .unwrap();
        let published: serde_json::Value = serde_json::from_str(&slot.patch_json)?;
        assert_eq!(published["route"], expected["route"]);
        assert_eq!(
            published["set"]["matrix.1.depth"],
            expected["set"]["matrix.1.depth"]
        );
        assert_eq!(published["preset"], applied["preset"]);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn changed_controls_reveal_draft_sound_and_matrix_without_publishing() -> anyhow::Result<()> {
        use rizz_vm::forge::modulation::RouteField;

        let (_folder, mut s, track) = instrument()?;
        let doc = s.song.doc().clone();
        let target = Target {
            track,
            slot: doc.track(track).unwrap().native_instrument().unwrap().id,
            revision: s.song.ctl.document_revision(),
        };
        open(&mut s, target, None);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        settle(&mut rt);
        assert!(rt.find("forge-change-next").is_none());
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.set_plain("filter1.cutoff", 8000.)?;
                d.set_plain("osc1.pos", 0.72)?;
                d.set_route_field(1, RouteField::Destination, Some("osc1.pos"))?;
                d.set_plain("matrix.1.depth", -0.125)?;
                d.set_route_present(16, true)
            });
            assert!(s.notice.is_empty(), "{}", s.notice);
        });
        settle(&mut rt);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let original = draft.original().clone();
        let edited = draft.patch().clone();
        let revision = draft.edit_revision();
        rt.click("forge-compare");
        settle(&mut rt);
        assert!(rt.state.forge.editor.as_ref().unwrap().compare.comparing());
        for (button, expected) in [
            ("forge-change-next", "forge-deep-osc1.pos"),
            ("forge-change-next", "forge-deep-filter1.cutoff"),
            ("forge-change-next", "forge-matrix-1-dest"),
            ("forge-change-next", "forge-matrix-1-depth"),
            ("forge-change-next", "forge-matrix-16-dest"),
            ("forge-change-next", "forge-deep-osc1.pos"),
            ("forge-change-prev", "forge-matrix-16-dest"),
        ] {
            rt.click(button);
            settle(&mut rt);
            assert_eq!(active_control(&rt), expected);
            let e = rt.state.forge.editor.as_ref().unwrap();
            assert!(!e.compare.comparing());
            assert_eq!(e.draft.edit_revision(), revision);
            assert_eq!(e.draft.original(), &original);
            assert_eq!(e.draft.patch(), &edited);
            assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        }
        // A deleted route still counts in Compare but has no mounted draft
        // destination. Do not redirect navigation to a different slot or Add.
        rt.update(|s, _| {
            edit(s, target, |d| {
                d.cancel();
                d.set_route_present(1, false)
            });
            assert!(s.notice.is_empty(), "{}", s.notice);
        });
        settle(&mut rt);
        assert!(rt.find("forge-change-next").is_none());
        assert!(rt.find("forge-change-prev").is_none());
        assert!(rt.find("forge-changes-unavailable").is_some());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    /// Keyboard traversal: every editor control — group/page navigation, the
    /// paged knobs, and Apply/Cancel — must be reachable by Tab alone, knobs
    /// must step the draft from arrows, and Apply must submit from the keyboard.
    #[test]
    fn exact_entry_commits_cancels_and_retries() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-entry-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        let key = |rt: &mut Runtime<Studio>, k: rune::Key| {
            let event = rune::KeyEvent::from(k);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };

        // Focus the cutoff knob; Enter opens exact entry seeded with the
        // current physical readout.
        let before = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.value("filter1.cutoff"));
        rt.click("forge-deep-filter1.cutoff");
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-filter1.cutoff").is_some(),
            "exact entry input opens"
        );

        // Type a physical value and commit: the draft carries the canonical
        // normalized wire value for 1234 Hz.
        key(&mut rt, rune::Key::Text("1234".into()));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-filter1.cutoff").is_none(),
            "entry closes after commit"
        );
        let after = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.value("filter1.cutoff"));
        assert_ne!(before, after, "commit changed the draft value");
        let d = rizz_dsp::forge::params::DESCRIPTORS
            .iter()
            .find(|d| d.key == "filter1.cutoff")
            .unwrap();
        let plain = after
            .clone()
            .and_then(|v| v.as_f64().and_then(|x| d.denormalize(x)));
        assert!(
            plain.is_some_and(|hz| (hz - 1234.).abs() < 1.5),
            "committed value is physically 1234 Hz, got {plain:?}"
        );

        // Escape cancels without touching the draft. (A knob click itself is
        // a value gesture, so the reference is the post-click state.)
        rt.click("forge-deep-filter1.cutoff");
        rt.frame(0.016);
        let pre_cancel = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.value("filter1.cutoff"));
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        key(&mut rt, rune::Key::Text("9999".into()));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Escape);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-filter1.cutoff").is_none(),
            "escape closes the entry"
        );
        let kept = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.value("filter1.cutoff"));
        assert_eq!(kept, pre_cancel, "cancel left the draft untouched");

        // A rejected parse keeps the entry open and names the problem.
        rt.click("forge-deep-filter1.cutoff");
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        key(&mut rt, rune::Key::Text("loud noises".into()));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-filter1.cutoff").is_some(),
            "rejected parse keeps the entry open"
        );
        assert!(
            !rt.state.notice.is_empty(),
            "rejection is announced in the notice"
        );
        key(&mut rt, rune::Key::Escape);
        rt.frame(0.016);
        Ok(())
    }

    #[test]
    fn modulation_marks_appear_only_on_routed_destinations() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-mod-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);

        // The Wobble preset routes an LFO at filter cutoff with depth 0.32;
        // the Sound page must mark exactly the routed destinations.
        let routed: Vec<String> = rt
            .state
            .forge
            .editor
            .as_ref()
            .map(|e| {
                e.draft
                    .routes()
                    .iter()
                    .filter_map(|r| r["dest"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        assert!(!routed.is_empty(), "the wobble patch carries matrix routes");
        assert!(
            routed.iter().any(|d| d.starts_with("filter1.")),
            "at least one filter1 destination keeps this test non-vacuous: {routed:?}"
        );

        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        for dest in &routed {
            if dest.starts_with("filter1.") {
                assert!(
                    rt.find(&format!("forge-mod-{dest}")).is_some(),
                    "routed destination {dest} is marked"
                );
            }
        }
        assert!(
            rt.find("forge-mod-filter1.drive").is_none()
                && rt.find("forge-mod-filter1.resonance").is_none(),
            "unrouted controls stay unmarked"
        );
        Ok(())
    }

    #[test]
    fn envelope_points_drag_to_new_times_and_cancel_restores() -> anyhow::Result<()> {
        let folder = Folder(std::env::temp_dir().join(format!(
            "rune-editor-envdrag-{}",
            rizz_core::ProjectId::new()
        )));
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        // env2 group: the strip renders with drag handles.
        rt.update(|s, _| s.forge.controls.group = 6);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.find("forge-adsr2-preview").is_some(),
            "cohesive envelope preview renders"
        );
        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let attack0 = plain(&rt, "env2.attack");

        // Drag the attack peak right: attack time grows.
        let (x, y) = rt
            .find("forge-adsr-handle-attack-time")
            .expect("attack handle present");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 60., y);
        rt.frame(0.016);
        rt.pointer_up(x + 60., y);
        rt.frame(0.016);
        let attack1 = plain(&rt, "env2.attack");
        assert!(
            attack1 > attack0,
            "dragging right grew the attack: {attack0} -> {attack1}"
        );

        // Cancel mid-drag restores the pre-gesture value exactly.
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 40., y);
        rt.frame(0.016);
        rt.cancel_pointer();
        rt.frame(0.016);
        let restored = plain(&rt, "env2.attack");
        assert!(
            (restored - attack1).abs() < 1e-6,
            "cancel restored the pre-drag attack: {attack1} vs {restored}"
        );

        // The decay/sustain handle writes level on the vertical axis.
        let sustain0 = plain(&rt, "env2.sustain");
        let (dx_, dy_) = rt
            .find("forge-adsr-handle-decay-time-and-sustain-level")
            .expect("sustain handle present");
        rt.pointer_down(dx_, dy_);
        rt.pointer_move(dx_, dy_ - 20.);
        rt.frame(0.016);
        rt.pointer_up(dx_, dy_ - 20.);
        rt.frame(0.016);
        let sustain1 = plain(&rt, "env2.sustain");
        assert!(
            sustain1 > sustain0,
            "dragging up raised the sustain: {sustain0} -> {sustain1}"
        );

        // The right edge is fixed. Pulling the start of the release left
        // extends the tail; moving it right again shortens it.
        let release = "forge-adsr-handle-release-time";
        let before = plain(&rt, "env2.release");
        let (x, y) = rt.find(release).expect("release handle present");
        rt.pointer_down(x, y);
        rt.pointer_move(x - 32., y);
        rt.frame(0.016);
        rt.pointer_up(x - 32., y);
        rt.frame(0.016);
        let longer = plain(&rt, "env2.release");
        let (left, y) = rt.find(release).unwrap();
        assert!(
            longer > before && left < x,
            "left drag: {before} → {longer}"
        );
        rt.pointer_down(left, y);
        rt.pointer_move(left + 16., y);
        rt.frame(0.016);
        assert!(plain(&rt, "env2.release") < longer);
        assert!(rt.find(release).unwrap().0 > left);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(plain(&rt, "env2.release"), longer);
        assert_eq!(plain(&rt, "env2.sustain"), sustain1);
        Ok(())
    }

    /// WI-ADSR-13: the cohesive ENV1 section — canonical curve and status,
    /// direct-manipulation and lane edits previewing into the draft, retrigger
    /// choice stepping, session cancel discarding every edit, and reopen
    /// restoring the original sound.
    #[test]
    fn adsr1_section_curve_edits_cancel_reopen() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-adsr1-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.frame(0.016);
        rt.frame(0.016);

        // The cohesive section renders its canonical structure: title, DSP
        // preview with the three direct-manipulation handles, the status
        // line, seven scalar lanes in focus order and the retrigger lane.
        for key in [
            "forge-adsr1",
            "forge-adsr1-title",
            "forge-adsr1-preview",
            "forge-adsr1-status",
            "forge-adsr-handle-attack-time",
            "forge-adsr-handle-decay-time-and-sustain-level",
            "forge-adsr-handle-release-time",
            "forge-adsr-lanes",
            "forge-adsr-curve-lanes",
            "forge-adsr-retrigger",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        for control in [
            "env1.attack",
            "env1.decay",
            "env1.sustain",
            "env1.release",
            "env1.attack_curve",
            "env1.decay_curve",
            "env1.release_curve",
        ] {
            assert!(
                rt.find(&format!("forge-tile-{control}")).is_some(),
                "missing scalar lane {control}"
            );
        }
        // The status line is the canonical compact readout, not host copy.
        let status = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-adsr1-status"))
            .and_then(|e| e.text)
            .unwrap_or_default();
        assert!(
            status.starts_with("A ") && status.contains("· D ") && status.contains("· S "),
            "status is not the canonical readout: {status:?}"
        );
        // Generic grid chrome is gone for envelope groups: no viz strip, no
        // page buttons (every control of the section is visible at once).
        assert!(rt.find("forge-viz-env1").is_none());
        assert!(rt.find("forge-deep-next-page").is_none());

        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let attack0 = plain(&rt, "env1.attack");

        // Edit 1 — rotary keyboard. The roving anchor starts on attack
        // (canonical focus order 1), so the knob stop in the Tab ring is the
        // attack lane; stepping it mutates the draft immediately, which is
        // the audible preview path: the session auditions every draft
        // revision through the instrument.
        let tile = "forge-deep-env1.attack";
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some(tile) {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some(tile),
            "attack lane unreachable in the focus ring"
        );
        send(&mut rt, rune::Key::Up);
        let attack1 = plain(&rt, "env1.attack");
        assert!(
            attack1 > attack0,
            "keyboard stepping did not preview into the draft: {attack0} -> {attack1}"
        );

        // Edit 2 — exact entry on release. Page Down is the canonical
        // control-selection gesture: three steps rove the anchor from attack
        // (order 1) to release (order 4) with focus following.
        for _ in 0..3 {
            send(&mut rt, rune::Key::PageDown);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-env1.release"),
            "Page Down did not rove focus to the release lane"
        );
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-env1.release").is_some(),
            "exact entry did not open"
        );
        send(&mut rt, rune::Key::Text("1.5".into()));
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        let release = plain(&rt, "env1.release");
        assert!(
            (release - 1.5).abs() < 1e-3,
            "exact entry did not land the canonical parse: {release}"
        );

        // Edit 3 — retrigger stepping cycles the canonical choice names.
        // Four more Page Down steps rove from release (4) to retrigger (8).
        let value_text = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-deep-env1.retrigger-value"))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        let mode0 = value_text(&rt);
        for _ in 0..4 {
            send(&mut rt, rune::Key::PageDown);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-env1.retrigger"),
            "Page Down did not rove focus to the retrigger lane"
        );
        send(&mut rt, rune::Key::Right);
        let mode1 = value_text(&rt);
        assert_ne!(mode0, mode1, "retrigger lane did not step the choice");
        assert!(
            ["restart", "legato", "reset-to-zero"].contains(&mode1.as_str()),
            "retrigger shows a non-canonical alias: {mode1:?}"
        );

        // Edit 4 — direct manipulation: drag the attack handle right and the
        // draft attack time grows.
        let attack_pre_drag = plain(&rt, "env1.attack");
        let (x, y) = rt
            .find("forge-adsr-handle-attack-time")
            .expect("attack handle present");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 40., y);
        rt.frame(0.016);
        rt.pointer_up(x + 40., y);
        rt.frame(0.016);
        let attack_post = plain(&rt, "env1.attack");
        assert!(
            attack_post > attack_pre_drag,
            "handle drag did not preview into the draft: {attack_pre_drag} -> {attack_post}"
        );

        // Every edit so far lives only in the draft: the document patch is
        // byte-identical to the original.
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "preview edits leaked into the document before Apply"
        );

        // Cancel the session: the draft is discarded wholesale.
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert!(
            rt.state.forge.editor.is_none(),
            "cancel did not close the session"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel mutated the document"
        );

        // Reopen: the section shows the original sound's values, not the
        // cancelled edits.
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-adsr1-preview").is_some());
        let reopened_attack = plain(&rt, "env1.attack");
        assert!(
            reopened_attack < attack_post,
            "reopen kept cancelled edits: {reopened_attack} vs {attack_post}"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    /// WI filter phase: the cohesive filter-response section — canonical
    /// curve, keyboard/exact-entry/choice/drag edits previewing into the
    /// draft, supplementary drive/vowel lanes, cancel and reopen.
    #[test]
    fn filter1_response_section_edits_cancel_reopen() -> anyhow::Result<()> {
        let folder = Folder(std::env::temp_dir().join(format!(
            "rune-editor-filter1-{}",
            rizz_core::ProjectId::new()
        )));
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 860.),
            (1100., 860.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);

        // Canonical structure: title, status, the three choice lanes, the
        // response preview with its drag handle, axis and gain feedback, the
        // cutoff/resonance pair and the supplementary drive/vowel lanes.
        for key in [
            "forge-filter1",
            "forge-filter1-title",
            "forge-filter1-status",
            "forge-filter1-response",
            "forge-filter1-axis",
            "forge-filter1-gain",
            "forge-filter1-pair",
            "forge-filter1-supplementary",
            "forge-deep-filter1.mode",
            "forge-deep-filter1.cascade",
            "forge-deep-filter1.negative",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        for control in [
            "filter1.cutoff",
            "filter1.resonance",
            "filter1.drive",
            "filter1.vowel",
        ] {
            assert!(
                rt.find(&format!("forge-tile-{control}")).is_some(),
                "missing rotary lane {control}"
            );
        }
        assert!(rt.find("forge-viz-filter1").is_none());

        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let resonance_original = plain(&rt, "filter1.resonance");

        // Keyboard stepping: cutoff is canonical focus order 1, so the
        // roving anchor starts there. Up raises the cutoff frequency.
        let cutoff0 = plain(&rt, "filter1.cutoff");
        let tile = "forge-deep-filter1.cutoff";
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some(tile) {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some(tile),
            "cutoff lane unreachable"
        );
        send(&mut rt, rune::Key::Up);
        let cutoff1 = plain(&rt, "filter1.cutoff");
        assert!(
            cutoff1 > cutoff0,
            "keyboard stepping did not preview into the draft: {cutoff0} -> {cutoff1}"
        );

        // Exact entry on resonance: one Page Down roves to focus order 2
        // even though resonance is later in catalog order — the cohesive
        // keyboard sequence is the shared focus order, not catalog order.
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-filter1.resonance"),
            "Page Down did not rove in canonical focus order"
        );
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        send(&mut rt, rune::Key::Text("0.65".into()));
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        let resonance = plain(&rt, "filter1.resonance");
        assert!(
            (resonance - 0.65).abs() < 0.02,
            "exact entry did not land the canonical parse: {resonance}"
        );

        // Mode stepping cycles canonical response names only.
        let value_text = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-deep-filter1.mode-value"))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        let mode0 = value_text(&rt);
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-filter1.mode"),
            "mode lane not in canonical focus order"
        );
        send(&mut rt, rune::Key::Right);
        let mode1 = value_text(&rt);
        assert_ne!(mode0, mode1, "mode lane did not step the choice");
        assert!(
            [
                "off", "low", "band", "high", "notch", "peak", "ladder", "comb", "formant"
            ]
            .contains(&mode1.as_str()),
            "mode shows a non-canonical alias: {mode1:?}"
        );

        // Direct manipulation while the response is live: horizontal drag
        // moves cutoff on the normalized log axis, vertical moves resonance.
        if mode1 == "off" {
            send(&mut rt, rune::Key::Right);
        }
        rt.frame(0.016);
        if let Some((x, y)) = rt.find("forge-filter1-handle") {
            let pre_cut = plain(&rt, "filter1.cutoff");
            let pre_res = plain(&rt, "filter1.resonance");
            rt.pointer_down(x, y);
            rt.pointer_move(x + 30., y - 20.);
            rt.frame(0.016);
            rt.pointer_up(x + 30., y - 20.);
            rt.frame(0.016);
            assert!(
                plain(&rt, "filter1.cutoff") > pre_cut,
                "horizontal drag did not raise the cutoff"
            );
            assert!(
                plain(&rt, "filter1.resonance") > pre_res,
                "vertical drag did not raise the resonance"
            );

            // Cancel mid-drag restores both baselines exactly.
            let mid_cut = plain(&rt, "filter1.cutoff");
            rt.pointer_down(x, y);
            rt.pointer_move(x - 25., y);
            rt.frame(0.016);
            rt.cancel_pointer();
            rt.frame(0.016);
            assert!(
                (plain(&rt, "filter1.cutoff") - mid_cut).abs() < 1e-6,
                "cancel did not restore the pre-drag cutoff"
            );
        } else {
            panic!("response handle missing while mode is {mode1}");
        }

        // Draft-only until Apply; cancel discards everything; reopen shows
        // the original sound.
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "preview edits leaked into the document before Apply"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel mutated the document"
        );
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-filter1-response").is_some());
        assert_eq!(
            plain(&rt, "filter1.resonance"),
            resonance_original,
            "reopen kept cancelled edits instead of the original sound"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    /// WI oscillator phase: the cohesive oscillator source section — table
    /// and warp choices, waveform sweep direct manipulation, canonical focus
    /// order across eleven lanes, cancel and reopen.

    #[test]
    fn matrix_rows_focus_order_is_canonical_docked_wide_and_compact() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        let preset = presets::ALL.iter().find(|p| p.has_macros()).unwrap();
        assert!(select_for_editor(&mut s, track, preset.name));
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.frame(0.5);
        reach(&mut rt, "forge-tab-Matrix");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        // Occupy a second row through the canonical add control so the walk
        // proves row chaining, not just one row's internal order.
        reach(&mut rt, "forge-matrix-add");
        key(&mut rt, Key::Enter);
        settle(&mut rt);

        // Canonical per-row order: source, via, destination, depth, remove.
        // Rows chain in matrix-slot order and the walk ends at the add
        // control. Occupied slots come from the draft itself so the oracle
        // never hard-codes fixture content.
        let expected_sequence = |rt: &Runtime<Studio>| {
            let mut slots: Vec<u64> = rt
                .state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .routes()
                .iter()
                .filter_map(|r| r["slot"].as_u64())
                .collect();
            slots.sort_unstable();
            let mut keys = Vec::new();
            for slot in slots {
                for field in ["source", "via", "dest", "depth", "route"] {
                    keys.push(format!("forge-matrix-{slot}-{field}"));
                }
            }
            keys
        };
        let walk = |rt: &mut Runtime<Studio>, expected: &[String]| {
            reach(rt, &expected[0]);
            let mut seen = vec![active_control(rt)];
            for _ in 0..expected.len() + 4 {
                if seen.len() >= expected.len() {
                    break;
                }
                key(rt, Key::Right);
                settle(rt);
                seen.push(active_control(rt));
            }
            seen
        };

        // Wide geometry.
        let expected = expected_sequence(&rt);
        assert!(
            expected.len() >= 10,
            "fixture must occupy at least two rows: {expected:?}"
        );
        let seen = walk(&mut rt, &expected);
        assert_eq!(seen, expected, "wide docked ring order");

        // Compact geometry: shrink until the rows stack, confirmed by the
        // via control painting below its row's source instead of beside it.
        rt.set_viewport((560., 512.), 1.);
        rt.frame(0.5);
        rt.frame(0.016);
        settle(&mut rt);
        let geometry = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
        };
        let first_source = expected[0].clone();
        let first_via = expected[1].clone();
        let (srect, vrect) = (
            geometry(&rt, &first_source).expect("source painted"),
            geometry(&rt, &first_via).expect("via painted"),
        );
        assert!(
            vrect[1] > srect[1] + 4.,
            "compact layout must stack via below source: source {srect:?} via {vrect:?}"
        );
        let dest = geometry(&rt, &expected[2]).expect("destination painted");
        let depth = geometry(&rt, &expected[3]).expect("depth painted");
        assert!(
            (srect[0] - vrect[0]).abs() <= 1.
                && vrect[1] >= srect[1] + srect[3]
                && (vrect[1] - dest[1]).abs() <= 1.
                && dest[0] >= vrect[0] + vrect[2]
                && dest[0] + dest[2] <= srect[0] + srect[2] + 1.
                && depth[1] >= dest[1] + dest[3],
            "compact controls must share a left edge and fit three distinct lines: {srect:?} {vrect:?} {dest:?} {depth:?}"
        );
        let expected_compact = expected_sequence(&rt);
        assert_eq!(expected_compact, expected, "same rows survive compaction");
        let seen_compact = walk(&mut rt, &expected_compact);
        assert_eq!(seen_compact, expected_compact, "compact docked ring order");
        Ok(())
    }

    #[test]
    fn matrix_remove_rechecks_release_after_viewport_shrink() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        let preset = presets::ALL.iter().find(|p| p.has_macros()).unwrap();
        assert!(select_for_editor(&mut s, track, preset.name));
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let wide = (1280., 720.);
        let compact = (560., 512.);
        let mut rt = Runtime::new(s, crate::view, wide, Env::new(true, 1.));
        rt.frame(0.016);
        rt.frame(0.5);
        reach(&mut rt, "forge-tab-Matrix");
        key(&mut rt, Key::Enter);
        reach(&mut rt, "forge-matrix-add");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        let remove = "forge-matrix-2-route";
        let document = rt.state.song.doc().clone();
        let history = |s: &Studio| {
            let stack = s.song.ctl.undo_stack();
            (
                stack.undo_len(),
                stack.redo_len(),
                s.song.ctl.document_revision(),
            )
        };
        let before = history(&rt.state);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let patch = draft.patch().clone();
        let generation = draft.edit_revision();
        assert_eq!(draft.routes().len(), 2);
        for offset in [0., 8.] {
            rt.update(|s, tx| dock::focus(s, tx, remove));
            settle(&mut rt);
            assert_eq!(active_control(&rt), remove);
            let (x, y) = rt.find(remove).unwrap();
            assert!(x + offset > compact.0);
            rt.pointer_down(x + offset, y + offset);
            rt.frame(0.016);
            let stamp = rt.state.forge.controls.matrix_remove_down;
            assert_eq!(stamp.map(|(_, id, rev)| (id, rev)), Some((2, generation)));
            rt.set_viewport(compact, 1.);
            rt.frame(0.5);
            settle(&mut rt);
            // No move/leave event intervenes. The captured press can still
            // activate even though the same point is outside the new window.
            rt.pointer_up(x + offset, y + offset);
            rt.frame(0.016);
            settle(&mut rt);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(draft.patch().clone(), patch);
            assert_eq!(draft.edit_revision(), generation);
            assert_eq!(history(&rt.state), before);
            assert!(std::sync::Arc::ptr_eq(&document, rt.state.song.doc()));
            rt.set_viewport(wide, 1.);
            rt.frame(0.5);
            settle(&mut rt);
        }
        rt.update(|s, tx| dock::focus(s, tx, remove));
        settle(&mut rt);
        assert_eq!(active_control(&rt), remove);
        rt.click(remove);
        settle(&mut rt);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), generation + 1);
        assert_eq!(draft.routes().len(), 1);
        assert_eq!(draft.routes()[0]["slot"], 1);
        assert_eq!(active_control(&rt), "forge-matrix-add");
        assert_eq!(history(&rt.state), before);
        assert!(std::sync::Arc::ptr_eq(&document, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn docked_matrix_overflow_keeps_tabs_and_apply_visible_at_1080p() -> anyhow::Result<()> {
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        let preset = presets::ALL.iter().find(|p| p.has_macros()).unwrap();
        assert!(select_for_editor(&mut s, track, preset.name));
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        // The acceptance geometry: 1920x1080.
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.frame(0.5);
        reach(&mut rt, "forge-tab-Matrix");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        // Two occupied rows overflow the docked panel at this height.
        reach(&mut rt, "forge-matrix-add");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        // Dirty the draft so Apply is enabled and part of the bar.
        reach(&mut rt, "forge-matrix-add");
        key(&mut rt, Key::Enter);
        settle(&mut rt);

        let viewport = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-viewport"))
            .map(|e| e.rect)
            .expect("matrix overflow must wrap the editor in the scroll viewport");
        println!("viewport rect {viewport:?}");

        // Navigate deep into the matrix: reveals scroll the content down to
        // the lowest rows, which is exactly where an unpinned bar leaves.
        reach(&mut rt, "forge-matrix-add");
        settle(&mut rt);

        // The bar must be actively stuck, not merely coincidentally visible:
        // a positive sticky shift proves the content really scrolled under it.
        let bar = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k == "forge-bar" || k == "forge-browser-bar")
            })
            .expect("the action bar stays mounted");
        assert!(
            bar.stuck_xy[1] > 1.0,
            "the bar must stick while matrix content scrolls beneath: stuck_xy {:?}",
            bar.stuck_xy
        );

        for key in ["forge-apply", "forge-tab-Matrix", "forge-tab-Sound"] {
            let info = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must stay mounted"));
            let [x, y, w, h] = info.rect;
            let [vx, vy, vw, vh] = viewport;
            let visible_x = x + w > vx && x < vx + vw;
            let visible_y = y + h > vy && y < vy + vh;
            assert!(
                visible_x && visible_y,
                "{key} must stay visible inside the docked viewport: rect {x},{y},{w},{h} vs viewport {vx},{vy},{vw},{vh}"
            );
        }
        Ok(())
    }

    #[test]
    fn choice_step_direction_order_and_end_behavior_are_canonical() -> anyhow::Result<()> {
        // BABA2-07: choice stepping must follow the canonical descriptor
        // order in both directions and clamp at the ends — never wrap — in
        // every section, because the scalar conversion the keyboard, wheel
        // and chevron gestures share clamps positions to the wire range.
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        s.switch(crate::Page::Devices);
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("forge-edit");
        rt.frame(0.016);

        let value = |rt: &mut Runtime<Studio>, key: &str| {
            let mut out = None;
            rt.update(|s, _| {
                out = s
                    .forge
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .value(key)
                    .and_then(|v| v.as_str().map(str::to_owned));
            });
            out
        };
        let group = |rt: &mut Runtime<Studio>, g: usize| {
            rt.update(|s, _| s.forge.controls.group = g);
            rt.frame(0.016);
        };
        let step = |rt: &mut Runtime<Studio>, key: &str, forward: bool| {
            let zone = if forward { "forward" } else { "back" };
            rt.click(&format!("forge-deep-{key}-{zone}"));
            rt.frame(0.016);
        };

        // Canonical item orders, straight from the descriptor catalog: the
        // oracle is never derived from the implementation under test.
        fn items_for(key: &str) -> &'static [&'static str] {
            match key {
                "filter1.mode" => &[
                    "off", "low", "band", "high", "notch", "peak", "ladder", "comb", "formant",
                ],
                _ => &[
                    "sine",
                    "triangle",
                    "saw-up",
                    "saw-down",
                    "square",
                    "pulse",
                    "hold",
                    "smooth-random",
                    "steps",
                ],
            }
        }
        let cases: [(usize, &str, &[&str]); 2] = [
            (
                3,
                "filter1.mode",
                &[
                    "off", "low", "band", "high", "notch", "peak", "ladder", "comb", "formant",
                ],
            ),
            (
                8,
                "lfo1.shape",
                &[
                    "sine",
                    "triangle",
                    "saw-up",
                    "saw-down",
                    "square",
                    "pulse",
                    "hold",
                    "smooth-random",
                    "steps",
                ],
            ),
        ];
        for (g, key, items) in cases {
            group(&mut rt, g);
            // Walk forward through the whole list plus extra presses: every
            // step must produce the next canonical item, and the walk must
            // stop at the final item instead of wrapping to the first.
            let start = value(&mut rt, key).expect("choice must read back");
            let start_index = items
                .iter()
                .position(|&i| i == start)
                .unwrap_or_else(|| panic!("{key} value {start} must be a canonical item"));
            for press in 1..=(items.len() + 2) {
                step(&mut rt, key, true);
                let now = value(&mut rt, key).unwrap();
                let expected = items[(start_index + press).min(items.len() - 1)];
                assert_eq!(
                    now, expected,
                    "{key} forward press {press} from {start}: canonical order clamps at the end"
                );
            }
            // Backward the same way: reverse canonical order, clamped low.
            let top = value(&mut rt, key).unwrap();
            let top_index = items.iter().position(|&i| i == top).unwrap();
            for press in 1..=(items.len() + 2) {
                step(&mut rt, key, false);
                let now = value(&mut rt, key).unwrap();
                let expected = items[top_index.saturating_sub(press)];
                assert_eq!(
                    now, expected,
                    "{key} backward press {press}: canonical reverse order clamps at the start"
                );
            }
        }

        // Keyboard direction agrees with the chevrons: Up steps forward
        // through the canonical order, Down backward. The pointer press that
        // focuses the lane itself advances once, which the oracle accounts
        // for by reading after the click.
        group(&mut rt, 3);
        rt.click("forge-deep-filter1.mode-value");
        rt.frame(0.016);
        rt.frame(0.016);
        rt.frame(0.016);
        let focused = value(&mut rt, "filter1.mode").unwrap();
        let index = items_for("filter1.mode")
            .iter()
            .position(|&i| i == focused)
            .unwrap();
        key(&mut rt, Key::Up);
        rt.frame(0.016);
        let after_up = value(&mut rt, "filter1.mode").unwrap();
        assert_eq!(
            after_up,
            items_for("filter1.mode")[(index + 1).min(8)],
            "Up steps forward through the canonical order"
        );
        key(&mut rt, Key::Down);
        rt.frame(0.016);
        assert_eq!(
            value(&mut rt, "filter1.mode").unwrap(),
            focused,
            "Down steps back to the pre-Up value"
        );
        Ok(())
    }

    #[test]
    fn matrix_section_routes_depths_cancel_reopen() -> anyhow::Result<()> {
        use rizz_vm::forge::modulation::SOURCES;
        use rune::Key;
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let revision = s.song.ctl.document_revision();
        s.switch(crate::Page::Devices);
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.click("forge-tab-Matrix");
        rt.frame(0.016);

        // Canonical cohesive structure: title, status and one row per
        // occupied slot, then the first-free add control.
        for key in [
            "forge-matrix-title",
            "forge-matrix-status",
            "forge-matrix-add",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        let draft_routes = |rt: &Runtime<Studio>| {
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .routes()
                .to_vec()
        };
        let initial = draft_routes(&rt).len();

        // The add control populates the first free slot with the canonical
        // neutral route: first source, first destination, zero depth and
        // the optional via field omitted rather than nulled.
        rt.click("forge-matrix-add");
        rt.frame(0.016);
        let routes = draft_routes(&rt);
        assert_eq!(routes.len(), initial + 1);
        let added = routes
            .iter()
            .max_by_key(|r| r["slot"].as_u64())
            .unwrap()
            .clone();
        let slot = added["slot"].as_u64().unwrap();
        assert_eq!(added["source"].as_str().unwrap(), SOURCES[0]);
        assert_eq!(added["depth"].as_f64().unwrap(), 0.);
        assert!(
            added.get("via").is_none(),
            "neutral route must omit via: {added}"
        );
        let row_key = format!("forge-matrix-row-{slot}");
        assert!(rt.find(&row_key).is_some(), "missing row {row_key}");

        // Depth edits are signed overrides on top of the route's stored
        // depth: Down decreases, Delete resets to the stored zero.
        let depth_key = format!("forge-matrix-{slot}-depth");
        let depth_plain = format!("matrix.{slot}.depth");
        let depth = |rt: &Runtime<Studio>| {
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .plain(&depth_plain)
        };
        rt.click(&depth_key);
        rt.frame(0.016);
        let mut ev = rune::KeyEvent::from(Key::Down);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
        assert!(depth(&rt).unwrap() < 0., "depth override must go negative");
        ev = rune::KeyEvent::from(Key::Delete);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
        assert_eq!(depth(&rt), Some(0.), "Delete must reset the override");

        // Removal clears the slot's depth override alongside the row.
        ev = rune::KeyEvent::from(Key::Down);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
        assert!(depth(&rt).unwrap() < 0.);
        rt.click(&format!("forge-matrix-{slot}-route"));
        rt.frame(0.016);
        assert_eq!(draft_routes(&rt).len(), initial);
        assert_eq!(depth(&rt), None, "removal must clear the depth override");

        // Cancel is transactional: every matrix topology and depth edit
        // discards, and the reopened draft matches the printed patch.
        rt.click("forge-matrix-add");
        rt.frame(0.016);
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.click("forge-tab-Matrix");
        rt.frame(0.016);
        let reopened = rt.state.forge.editor.as_ref().unwrap().draft.routes().len();
        assert_eq!(reopened, initial, "cancel must discard matrix edits");
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "no print may reach the document"
        );
        let _ = track;
        Ok(())
    }

    /// Pointer regression: cohesive choice and toggle lanes mutate through
    /// the same canonical step path as the keyboard — chevron hit zones step
    /// backwards and forwards, a lane press advances once, the wheel steps —
    /// while every edit stays draft-only until Apply and Cancel restores.
    #[test]
    fn pointer_steps_choice_and_toggle_lanes_docked() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        enable_both_history_actions(&mut s, track)?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.frame(0.5);
        // Section group 3 is the canonical filter-response page.
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.value(key))
        };
        let committed = |rt: &Runtime<Studio>| {
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json
                .clone()
        };

        // Multi-choice lane: the forward chevron steps exactly one choice
        // and anchors the dock ring on the lane, so follow-up keyboard
        // edits land where the pointer acted.
        let mode0 = plain(&rt, "filter1.mode").expect("mode lane in draft");
        reach(&mut rt, "forge-deep-filter1.mode");
        rt.click("forge-deep-filter1.mode-forward");
        rt.frame(0.016);
        let mode1 = plain(&rt, "filter1.mode").unwrap();
        assert_ne!(mode1, mode0, "forward chevron must step the choice");
        assert_eq!(
            active_control(&rt),
            "forge-deep-filter1.mode",
            "pointer press must anchor the dock ring on the lane"
        );
        // The back chevron reverses exactly that one step — had the press
        // double-fired through the lane's own handler the value would
        // differ from the original.
        rt.click("forge-deep-filter1.mode-back");
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "filter1.mode").unwrap(),
            mode0,
            "back chevron must reverse exactly one step"
        );
        // A press on the lane itself advances once, matching matrix lanes.
        rt.click("forge-deep-filter1.mode");
        rt.frame(0.016);
        assert_ne!(
            plain(&rt, "filter1.mode").unwrap(),
            mode0,
            "lane press must advance the choice"
        );
        rt.click("forge-deep-filter1.mode-back");
        rt.frame(0.016);
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), mode0);

        // The wheel steps through the same canonical path: upward ticks
        // advance, downward ticks reverse.
        let (x, y) = rt.find("forge-deep-filter1.mode").unwrap();
        rt.wheel_event(rune::WheelEvent::new(0., -40.).at(x, y));
        rt.frame(0.016);
        let wheeled = plain(&rt, "filter1.mode").unwrap();
        assert_ne!(wheeled, mode0, "wheel up must step the choice");
        rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "filter1.mode").unwrap(),
            mode0,
            "wheel down must reverse the step"
        );

        // Four high-resolution wheel packets should land at the same mode
        // as one full detent. Partial packets must not change the draft.
        for _ in 0..3 {
            rt.wheel_event(rune::WheelEvent::new(0., -10.).at(x, y));
            rt.frame(0.016);
            assert_eq!(plain(&rt, "filter1.mode").unwrap(), mode0);
        }
        rt.wheel_event(rune::WheelEvent::new(0., -10.).at(x, y));
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "filter1.mode").unwrap(),
            wheeled,
            "four quarter-detents must equal one full detent"
        );
        rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
        rt.frame(0.016);
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), mode0);

        // A different input modality supersedes a partial wheel step, even
        // when that input is a no-op at the lower bound.
        rt.click("forge-deep-filter1.mode-back");
        rt.frame(0.016);
        let off = serde_json::json!("off");
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), off);
        rt.wheel_event(rune::WheelEvent::new(0., -30.).at(x, y));
        rt.frame(0.016);
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), off);
        rt.click("forge-deep-filter1.mode-back");
        rt.frame(0.016);
        rt.wheel_event(rune::WheelEvent::new(0., -10.).at(x, y));
        rt.frame(0.016);
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), off);
        rt.click("forge-deep-filter1.mode-forward");
        rt.frame(0.016);
        assert_eq!(plain(&rt, "filter1.mode").unwrap(), mode0);

        // Boolean lane: canonical stepping clamps at both ends exactly like
        // the keyboard arrows, so the forward zone turns feedback on and
        // the back zone turns it off — one press, one step, never a double.
        let negative0 = plain(&rt, "filter1.negative").expect("toggle lane in draft");
        reach(&mut rt, "forge-deep-filter1.negative");
        rt.click("forge-deep-filter1.negative-forward");
        rt.frame(0.016);
        let negative1 = plain(&rt, "filter1.negative").unwrap();
        assert_ne!(negative1, negative0, "forward zone must step the boolean");
        assert_eq!(active_control(&rt), "forge-deep-filter1.negative");
        rt.click("forge-deep-filter1.negative-forward");
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "filter1.negative").unwrap(),
            negative1,
            "boolean stepping clamps at the end like the keyboard arrows"
        );
        rt.click("forge-deep-filter1.negative-back");
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "filter1.negative").unwrap(),
            negative0,
            "back zone must reverse the boolean step"
        );

        // Every pointer edit so far is draft-only: neither the document
        // revision nor the printed patch moved.
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(
            committed(&rt),
            original_patch,
            "no print may reach the document"
        );

        // ENV retrigger is a second multi-choice lane, two group steps
        // along the canonical pager (Filter1 -> Filter2 -> Envelope1);
        // stepping it through the hit zones must behave identically.
        reach(&mut rt, "forge-deep-next-group");
        key(&mut rt, rune::Key::Enter);
        reach(&mut rt, "forge-deep-next-group");
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        let retr0 = plain(&rt, "env1.retrigger").expect("retrigger lane in draft");
        reach(&mut rt, "forge-deep-env1.retrigger");
        rt.click("forge-deep-env1.retrigger-forward");
        rt.frame(0.016);
        assert_ne!(
            plain(&rt, "env1.retrigger").unwrap(),
            retr0,
            "retrigger forward chevron must step"
        );
        rt.click("forge-deep-env1.retrigger-back");
        rt.frame(0.016);
        assert_eq!(plain(&rt, "env1.retrigger").unwrap(), retr0);

        // Cancel is transactional across every pointer edit: with a live
        // retrigger step still uncommitted, cancelling discards it and the
        // reopened draft matches the printed patch byte-for-byte.
        rt.click("forge-deep-env1.retrigger-forward");
        rt.frame(0.016);
        assert_ne!(plain(&rt, "env1.retrigger").unwrap(), retr0);
        reach(&mut rt, "forge-cancel");
        key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(
            committed(&rt),
            original_patch,
            "cancel must restore the patch"
        );
        assert!(rt.find("forge-edit").is_some(), "cancel closes the session");
        let _ = track;
        Ok(())
    }

    /// WI-ENV-24: independent ENV1/2/3 target selection, scoped reset with
    /// retained matrix depth overrides, transactional Cancel and one Apply.
    #[test]
    fn envelope_targets_independent_reset_depth_cancel_apply() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-env24-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.frame(0.016);
        rt.frame(0.016);
        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let key = |rt: &mut Runtime<Studio>, k: rune::Key| {
            let event = rune::KeyEvent::from(k);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };

        // Canonical independent-target chrome: the selector offers all three
        // envelopes, the reset lane exists beside retrigger, and the routes
        // status line summarizes assignments for the inspected envelope.
        for k in [
            "forge-env-select-1",
            "forge-env-select-2",
            "forge-env-select-3",
            "forge-adsr1-reset",
            "forge-adsr1-routes-status",
        ] {
            assert!(rt.find(k).is_some(), "missing target chrome {k}");
        }

        // Edit env1.attack through the rotary lane: click focuses, arrows
        // step the canonical draft preview.
        rt.click("forge-deep-env1.attack");
        rt.frame(0.016);
        let attack1_0 = plain(&rt, "env1.attack");
        key(&mut rt, rune::Key::Up);
        let attack1_edited = plain(&rt, "env1.attack");
        assert!(attack1_edited > attack1_0, "env1 attack must step up");

        // Selecting Env 2 is navigation only: the draft edit revision does
        // not move, no undo history appears, and the env1 edit is retained.
        let edits_before = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .edit_revision();
        rt.click("forge-env-select-2");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-adsr2").is_some(), "env2 section must render");
        assert_eq!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .edit_revision(),
            edits_before,
            "target selection must never mutate the draft"
        );
        assert_eq!(
            plain(&rt, "env1.attack"),
            attack1_edited,
            "env1 edit retained"
        );
        // env2 is independent: its attack never moved while env1 was edited.
        let attack2_0 = plain(&rt, "env2.attack");
        assert!(
            (attack2_0 - attack1_edited).abs() > 1e-9,
            "env2 attack must be independent of the env1 edit"
        );

        // Edit two env2 controls so the scoped reset has multiple victims.
        rt.click("forge-deep-env2.decay");
        rt.frame(0.016);
        let decay2_0 = plain(&rt, "env2.decay");
        key(&mut rt, rune::Key::Up);
        assert!(plain(&rt, "env2.decay") > decay2_0, "env2 decay must step");
        rt.click("forge-deep-env2.sustain");
        rt.frame(0.016);
        let sustain2_0 = plain(&rt, "env2.sustain");
        key(&mut rt, rune::Key::Down);
        assert!(
            plain(&rt, "env2.sustain") < sustain2_0,
            "env2 sustain must step"
        );

        // Seed matrix topology as harness setup: env2 as a primary source
        // and as a via scaling another source, with a signed depth override
        // on the primary route. The evidence below is the authentic reset.
        rt.update(|s, _| {
            if let Some(e) = s.forge.editor.as_mut() {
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
        });
        rt.frame(0.016);
        rt.frame(0.016);

        // Assigned routes visualize beside the inspected envelope: one row
        // per slot, including the via assignment, canonical status text.
        assert_eq!(
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-adsr2-routes-status"))
                .and_then(|e| e.text)
                .unwrap_or_default(),
            "env2 assigned to 2 targets"
        );
        for slot in [2, 3] {
            assert!(
                rt.find(&format!("forge-adsr2-route-{slot}")).is_some(),
                "missing assigned route row {slot}"
            );
        }

        // The scoped reset: one press restores env2's controls and leaves
        // env1's edit, the matrix routes and the depth override untouched.
        rt.click("forge-adsr2-reset");
        rt.frame(0.016);
        assert_eq!(plain(&rt, "env2.decay"), decay2_0, "reset restores decay");
        assert_eq!(
            plain(&rt, "env2.sustain"),
            sustain2_0,
            "reset restores sustain"
        );
        assert_eq!(
            plain(&rt, "env1.attack"),
            attack1_edited,
            "reset leaves env1 alone"
        );
        assert_eq!(
            plain(&rt, "matrix.2.depth"),
            -0.5,
            "reset must retain the matrix depth override"
        );
        let routes = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .routes()
            .to_vec();
        assert!(
            routes.iter().any(|r| r["slot"] == 2) && routes.iter().any(|r| r["slot"] == 3),
            "reset must not touch matrix topology"
        );
        // Reset representation honesty: with env2 back at its opening sound
        // the reset lane disables again — the draft is not representationally
        // dirty for controls that match the opening.
        rt.frame(0.016);
        let reset_el = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-adsr2-reset"))
            .unwrap();
        assert!(reset_el.disabled, "reset must disable once nothing differs");

        // Cancel is transactional across every envelope and matrix edit.
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel must restore the patch byte-for-byte"
        );

        // One Apply: redo a single env1 edit and apply exactly once — the
        // document advances one revision carrying exactly that edit.
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.frame(0.016);
        rt.frame(0.016);
        rt.click("forge-deep-env1.attack");
        rt.frame(0.016);
        key(&mut rt, rune::Key::Up);
        let applied_attack = plain(&rt, "env1.attack");
        rt.click("forge-apply");
        assert_eq!(wait(&mut rt.state)?, track);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.ctl.document_revision(),
            revision + 1,
            "one Apply must be exactly one print"
        );
        let printed = rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        assert_ne!(printed, original_patch, "apply must print the edit");
        // The printed patch carries exactly the applied attack: reopening
        // the session drafts from the print, so the lane reads it back.
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 5);
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "env1.attack"),
            applied_attack,
            "printed patch carries the applied attack"
        );
        let _ = track;
        Ok(())
    }

    /// WI-MACRO-23: the cohesive macro strip visualizes source, via and
    /// unmapped lanes independently; edits preview into the draft, Cancel
    /// restores and one Apply prints exactly once.
    #[test]
    fn macro_strip_source_via_unmapped_cancel_apply() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-macro-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 16);
        rt.frame(0.016);
        rt.frame(0.016);

        // Canonical structure: the strip with eight independent lanes, each
        // carrying a rotary hit target above its read-only detail region.
        for key in [
            "forge-macrostrip",
            "forge-macro-title",
            "forge-macro-status",
        ] {
            assert!(rt.find(key).is_some(), "missing strip chrome {key}");
        }
        for n in 1..=8 {
            assert!(
                rt.find(&format!("forge-macro-item-{n}")).is_some(),
                "missing macro lane {n}"
            );
            assert!(
                rt.find(&format!("forge-tile-macro{n}")).is_some(),
                "missing rotary lane macro{n}"
            );
        }

        // Seed matrix topology as harness setup: macro1 as a primary source
        // on two destinations, macro2 through a via, macro2 itself scaling
        // another source. Every other lane stays unmapped.
        rt.update(|s, _| {
            if let Some(e) = s.forge.editor.as_mut() {
                let _ = e.draft.route(
                    1,
                    Some(serde_json::json!({"slot":1,"source":"macro1","dest":"filter1.cutoff","depth":0.4})),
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
        });
        rt.frame(0.016);
        rt.frame(0.016);

        // Source lanes visualize independently: macro1 reports two direct
        // routes, macro2 reports its direct route plus its via use, and the
        // rows name destinations with signed depths.
        let state = |rt: &Runtime<Studio>, n: usize| {
            let key = format!("forge-macro-state-{n}");
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key.as_str()))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        assert_eq!(state(&rt, 1), "2 direct routes");
        assert_eq!(state(&rt, 2), "1 direct route · 1 via use");
        // Unmapped lanes say so honestly and stay operable.
        for n in 3..=8 {
            assert_eq!(state(&rt, n), "Unmapped", "lane {n} must be unmapped");
        }
        let route_row = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-macro-1-route-0"))
            .and_then(|e| e.text)
            .unwrap_or_default();
        assert!(
            route_row.contains("filter1.cutoff") && route_row.contains("+0.40"),
            "route row must name destination and signed depth: {route_row:?}"
        );

        // Compact strip: at narrow width the lanes flow two per row inside
        // the same scrollable page, with every lane surviving compaction.
        rt.set_viewport((700., 760.), 1.);
        rt.frame(0.016);
        rt.frame(0.5);
        assert!(
            rt.find("forge-macrostrip").is_some(),
            "compact strip must still render"
        );
        assert!(
            rt.find("forge-macro-item-8").is_some(),
            "every lane survives compaction"
        );
        rt.set_viewport((1100., 760.), 1.);
        rt.frame(0.5);

        // Editing previews into the draft: click focuses the macro1 rotary,
        // arrows step the canonical wire value.
        rt.click("forge-deep-macro1");
        rt.frame(0.016);
        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let macro1_0 = plain(&rt, "macro1");
        let key = |rt: &mut Runtime<Studio>, k: rune::Key| {
            let event = rune::KeyEvent::from(k);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        key(&mut rt, rune::Key::Up);
        let macro1_edited = plain(&rt, "macro1");
        assert!(
            macro1_edited > macro1_0,
            "macro lane must step into the draft"
        );
        // Unmapped lanes edit identically: state preparation is meaningful
        // even before a route exists.
        rt.click("forge-deep-macro5");
        rt.frame(0.016);
        let macro5_0 = plain(&rt, "macro5");
        key(&mut rt, rune::Key::Up);
        assert!(
            plain(&rt, "macro5") > macro5_0,
            "unmapped lane must stay operable"
        );

        // Draft-only until Apply: the document never moved.
        assert_eq!(rt.state.song.ctl.document_revision(), revision);

        // Cancel is transactional across edits and seeded topology alike.
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel must restore the patch byte-for-byte"
        );

        // One Apply: redo one lane edit and print exactly once.
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 16);
        rt.frame(0.016);
        rt.frame(0.016);
        rt.click("forge-deep-macro1");
        rt.frame(0.016);
        key(&mut rt, rune::Key::Up);
        let applied = plain(&rt, "macro1");
        rt.click("forge-apply");
        assert_eq!(wait(&mut rt.state)?, track);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.ctl.document_revision(),
            revision + 1,
            "one Apply must be exactly one print"
        );
        assert_ne!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch
        );
        // Reopening drafts from the print: the lane reads the applied value.
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 16);
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(
            plain(&rt, "macro1"),
            applied,
            "print carries the applied macro"
        );
        let _ = track;
        Ok(())
    }

    #[test]
    fn osc1_section_waveform_edits_cancel_reopen() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-osc1-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 900.),
            (1100., 900.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 1);
        rt.frame(0.016);
        rt.frame(0.016);

        // Canonical structure: title, status, table + warp choice lanes, the
        // frame waveform, three primary rotary lanes and six tuning lanes.
        for key in [
            "forge-osc1",
            "forge-osc1-title",
            "forge-osc1-status",
            "forge-osc1-choices",
            "forge-osc1-waveform",
            "forge-osc1-primary",
            "forge-osc1-tuning",
            "forge-deep-osc1.table",
            "forge-deep-osc1.warp.mode",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        for control in [
            "osc1.pos",
            "osc1.level",
            "osc1.warp.amount",
            "osc1.unison",
            "osc1.detune",
            "osc1.curve",
            "osc1.spread",
            "osc1.blend",
            "osc1.random",
        ] {
            assert!(
                rt.find(&format!("forge-tile-{control}")).is_some(),
                "missing rotary lane {control}"
            );
        }
        assert!(rt.find("forge-viz-osc1").is_none());

        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };
        let pos_original = plain(&rt, "osc1.pos");

        // Canonical focus order: table is stop 1, so the roving anchor starts
        // on the table choice lane even though position is first in catalog
        // order. Two Page Downs rove to position (stop 3).
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-osc1.table") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-osc1.table"),
            "table lane is not the first keyboard stop"
        );

        // Table stepping cycles canonical recipe names.
        let table_text = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-deep-osc1.table-value"))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        let table0 = table_text(&rt);
        send(&mut rt, rune::Key::Right);
        let table1 = table_text(&rt);
        assert_ne!(table0, table1, "table lane did not step the choice");
        assert!(!table1.is_empty(), "table shows an empty alias");

        // Position stepping through canonical focus order: stops 2 and 3.
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-osc1.warp.mode"));
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-osc1.pos"),
            "position is not focus stop 3"
        );
        let pos0 = plain(&rt, "osc1.pos");
        send(&mut rt, rune::Key::Up);
        let pos1 = plain(&rt, "osc1.pos");
        assert!(
            pos1 > pos0,
            "keyboard stepping did not preview into the draft: {pos0} -> {pos1}"
        );

        // Exact entry on level (focus stop 4).
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-osc1.level"));
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        send(&mut rt, rune::Key::Text("0.8".into()));
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        let level = plain(&rt, "osc1.level");
        assert!(
            (level - 0.8).abs() < 0.02,
            "exact entry did not land the canonical parse: {level}"
        );

        // Waveform sweep: dragging horizontally across the strip moves the
        // frame position through one canonical transaction.
        if let Some((x, y)) = rt.find("forge-osc1-waveform") {
            let pre = plain(&rt, "osc1.pos");
            rt.pointer_down(x, y);
            rt.pointer_move(x + 60., y);
            rt.frame(0.016);
            rt.pointer_up(x + 60., y);
            rt.frame(0.016);
            let post = plain(&rt, "osc1.pos");
            assert!(
                (post - pre).abs() > 0.005,
                "waveform sweep did not move the frame position: {pre} -> {post}"
            );

            // Cancel mid-sweep restores the baseline exactly.
            let mid = plain(&rt, "osc1.pos");
            rt.pointer_down(x, y);
            rt.pointer_move(x - 30., y);
            rt.frame(0.016);
            rt.cancel_pointer();
            rt.frame(0.016);
            assert!(
                (plain(&rt, "osc1.pos") - mid).abs() < 1e-6,
                "cancel did not restore the pre-sweep position"
            );
        } else {
            panic!("waveform strip missing");
        }

        // Draft-only until Apply; cancel discards everything; reopen shows
        // the original sound.
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "preview edits leaked into the document before Apply"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel mutated the document"
        );
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 1);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-osc1-waveform").is_some());
        assert_eq!(
            plain(&rt, "osc1.pos"),
            pos_original,
            "reopen kept cancelled edits instead of the original sound"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    /// WI LFO phase: the cohesive rate + phase section — invariant-aware
    /// choice lanes, activity-dimmed scalars, canonical preview, focus
    /// order, cancel and reopen.
    #[test]
    fn lfo1_section_choices_activity_cancel_reopen() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-lfo1-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 900.),
            (1100., 900.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 8);
        rt.frame(0.016);
        rt.frame(0.016);

        // Canonical structure: title, status, choice lanes, preview, scalars.
        for key in [
            "forge-lfo1",
            "forge-lfo1-title",
            "forge-lfo1-status",
            "forge-lfo1-choices",
            "forge-lfo1-preview",
            "forge-lfo1-scalars",
            "forge-deep-lfo1.shape",
            "forge-deep-lfo1.sync",
            "forge-deep-lfo1.origin",
            "forge-deep-lfo1.global",
            "forge-deep-lfo1.bipolar",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        for control in [
            "lfo1.rate",
            "lfo1.fine",
            "lfo1.phase",
            "lfo1.delay",
            "lfo1.fade",
            "lfo1.width",
            "lfo1.count",
        ] {
            assert!(
                rt.find(&format!("forge-tile-{control}")).is_some(),
                "missing scalar lane {control}"
            );
        }
        assert!(rt.find("forge-viz-lfo1").is_none());

        // Canonical status: shape · rate · origin · bipolar.
        let status = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-lfo1-status"))
            .and_then(|e| e.text)
            .unwrap_or_default();
        assert!(
            status.split(" · ").count() == 4,
            "status is not the canonical four-part summary: {status:?}"
        );

        let choice_text = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        let plain = |rt: &Runtime<Studio>, key: &str| {
            rt.state
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.plain(key))
                .unwrap_or_default()
        };

        // Shape is canonical focus stop 1: the roving anchor starts there.
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-lfo1.shape") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-lfo1.shape"),
            "shape is not the first keyboard stop"
        );

        // Shape stepping cycles canonical shape names into the audible draft.
        let shape0 = choice_text(&rt, "forge-deep-lfo1.shape-value");
        send(&mut rt, rune::Key::Right);
        let shape1 = choice_text(&rt, "forge-deep-lfo1.shape-value");
        assert_ne!(shape0, shape1, "shape lane did not step");
        assert!(
            rt.state.forge.editor.as_ref().unwrap().draft.dirty(),
            "choice stepping did not preview into the draft"
        );

        // Canonical focus order: division is stop 2, origin 3, global 4,
        // bipolar 5, free rate 6.
        let order = [
            (2, "forge-deep-lfo1.sync"),
            (3, "forge-deep-lfo1.origin"),
            (4, "forge-deep-lfo1.global"),
            (5, "forge-deep-lfo1.bipolar"),
            (6, "forge-deep-lfo1.rate"),
        ];
        for (_, key) in order {
            send(&mut rt, rune::Key::PageDown);
            assert_eq!(
                focused(&rt).as_deref(),
                Some(key),
                "focus order broken at {key}"
            );
        }

        // Division stepping skips invariant-disabled options: wherever it
        // lands, whole-patch validation accepts it (the draft stays valid).
        send(&mut rt, rune::Key::PageUp);
        send(&mut rt, rune::Key::PageUp);
        send(&mut rt, rune::Key::PageUp);
        send(&mut rt, rune::Key::PageUp);
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-lfo1.sync"));
        let sync0 = choice_text(&rt, "forge-deep-lfo1.sync-value");
        send(&mut rt, rune::Key::Right);
        rt.frame(0.016);
        let sync1 = choice_text(&rt, "forge-deep-lfo1.sync-value");
        assert!(
            rt.state.forge.editor.is_some(),
            "division stepping destroyed the draft"
        );
        if sync0 == sync1 {
            // A no-op is only honest if every neighbour is disabled; the
            // lane must still render the canonical readout.
            assert!(!sync1.is_empty(), "sync lane renders empty");
        }

        // Width/step-count lanes carry the activity reason in help when the
        // shape does not use them.
        let width_help = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-tile-lfo1.width"))
            .and_then(|e| e.help)
            .unwrap_or_default();
        let count_help = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-tile-lfo1.count"))
            .and_then(|e| e.help)
            .unwrap_or_default();
        // At least one of the conditional lanes reports its inactivity for
        // the default non-pulse/non-steps shape, or the shape uses them.
        let shape_now = choice_text(&rt, "forge-deep-lfo1.shape-value");
        if shape_now != "pulse" {
            assert!(
                width_help.contains("inactive"),
                "width lane does not explain inactivity under {shape_now}: {width_help:?}"
            );
        }
        if shape_now != "steps" {
            assert!(
                count_help.contains("inactive"),
                "count lane does not explain inactivity under {shape_now}: {count_help:?}"
            );
        }

        // Rate keyboard stepping previews into the draft when free-running,
        // or is honestly inactive under a musical division. Either way the
        // draft validation holds.
        let rate0 = plain(&rt, "lfo1.rate");
        for _ in 0..40 {
            if focused(&rt).as_deref() == Some("forge-deep-lfo1.rate") {
                break;
            }
            send(&mut rt, rune::Key::PageDown);
        }
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-lfo1.rate"));
        send(&mut rt, rune::Key::Up);
        let rate1 = plain(&rt, "lfo1.rate");
        let sync_now = choice_text(&rt, "forge-deep-lfo1.sync-value");
        if sync_now == "free" {
            assert!(rate1 > rate0, "free rate did not step: {rate0} -> {rate1}");
        }

        // Draft-only until Apply; cancel discards; reopen shows the original.
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "preview edits leaked into the document before Apply"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel mutated the document"
        );
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 8);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-lfo1-preview").is_some());
        rt.click("forge-cancel");
        rt.frame(0.016);
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    /// Build the voice-section fixture the QA-VOICE-55 regression tests
    /// share: a factory preset applied over a one-note MIDI clip, opened in
    /// the deep editor at the voice group.
    fn voice_wide_view(s: &Studio, _: &mut Cx<Studio>) -> El {
        fx::view(s, 1100., 900.)
    }

    fn voice_narrow_view(s: &Studio, _: &mut Cx<Studio>) -> El {
        fx::view(s, 480., 760.)
    }

    fn voice_fixture(
        name: &str,
        view: fn(&Studio, &mut Cx<Studio>) -> El,
        size: (f32, f32),
    ) -> anyhow::Result<(Folder, Runtime<Studio>)> {
        let folder = Folder(std::env::temp_dir().join(format!(
            "rune-editor-{name}-{}",
            rizz_core::ProjectId::new()
        )));
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi, b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        s.song.ctl.assign_live_preset(track, presets::ALL[0].name)?;
        s.song.reindex();
        let mut rt = Runtime::new(s, view, size, Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 0);
        rt.frame(0.016);
        rt.frame(0.016);
        Ok((folder, rt))
    }

    fn lane_text(rt: &Runtime<Studio>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    fn draft_value(rt: &mut Runtime<Studio>, key: &str) -> String {
        let mut out = String::new();
        rt.update(|s, _| {
            out = s
                .forge
                .editor
                .as_ref()
                .and_then(|e| e.draft.value(key))
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_f64().map(|f| f.to_string()))
                })
                .unwrap_or_default()
        });
        out
    }

    #[test]
    fn voice_inactive_lanes_are_inert_across_every_input_modality() -> anyhow::Result<()> {
        let (_folder, mut rt) = voice_fixture("voice-inert", voice_wide_view, (1100., 900.))?;
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        // Exact inert state: mono mode (polyphony inactive) plus zero-base
        // glide with no raising route (trigger/type inactive).
        rt.update(|s, _| {
            super::edit(s, target, |draft| {
                draft.set("mode", "mono".into())?;
                draft.set_plain("glide.time", 0.)?;
                Ok(())
            });
        });
        for _ in 0..4 {
            rt.frame(0.016);
        }
        let trigger0 = lane_text(&rt, "forge-deep-glide.trigger-value");
        let type0 = lane_text(&rt, "forge-deep-glide.type-value");
        let poly0 = draft_value(&mut rt, "polyphony");
        assert!(!trigger0.is_empty() && !type0.is_empty() && !poly0.is_empty());

        // Pointer: chevron presses, lane-body presses and wheel input over
        // the inactive choice lanes must not mutate.
        rt.click("forge-deep-glide.trigger-forward");
        rt.click("forge-deep-glide.trigger-back");
        rt.click("forge-deep-glide.trigger");
        rt.click("forge-deep-glide.type-forward");
        rt.click("forge-deep-glide.type");
        for key in ["forge-deep-glide.trigger", "forge-deep-glide.type"] {
            let (x, y) = rt.find(key).unwrap();
            rt.wheel_xy(x, y, 0., -80.);
            rt.frame(0.016);
        }
        assert_eq!(
            lane_text(&rt, "forge-deep-glide.trigger-value"),
            trigger0,
            "pointer mutated inactive trigger"
        );
        assert_eq!(
            lane_text(&rt, "forge-deep-glide.type-value"),
            type0,
            "pointer mutated inactive type"
        );

        // Keyboard: focus the lane and step with arrows — still no mutation.
        // Focus reachability itself is the preserved inspection behavior.
        // The roving anchor seats at mode explicitly, then roves down the
        // canonical order to the inactive trigger lane.
        rt.update(|s, _| s.forge.controls.anchor = 0);
        rt.frame(0.016);
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-mode") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-mode"));
        for _ in 0..4 {
            send(&mut rt, rune::Key::PageDown);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-glide.trigger"),
            "inactive lanes must stay keyboard-reachable for inspection"
        );
        send(&mut rt, rune::Key::Right);
        send(&mut rt, rune::Key::Left);
        send(&mut rt, rune::Key::Up);
        assert_eq!(
            lane_text(&rt, "forge-deep-glide.trigger-value"),
            trigger0,
            "arrows mutated inactive trigger"
        );

        // Scalar inertness in mono: drag, wheel, keys, double-click reset and
        // exact entry all leave polyphony untouched.
        let (px, py) = rt.find("forge-tile-polyphony").unwrap();
        rt.pointer_down(px, py);
        rt.pointer_move(px, py - 30.);
        rt.pointer_up(px, py - 30.);
        rt.frame(0.016);
        rt.wheel_xy(px, py, 0., -80.);
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.anchor = 0);
        rt.frame(0.016);
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-mode") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-mode"));
        send(&mut rt, rune::Key::PageDown);
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-polyphony"));
        send(&mut rt, rune::Key::Up);
        send(&mut rt, rune::Key::Down);
        send(&mut rt, rune::Key::Delete);
        // Exact entry must not even open on an inactive lane.
        send(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(
            rt.find("forge-entry-polyphony").is_none(),
            "exact entry opened on an inactive lane"
        );
        assert_eq!(
            draft_value(&mut rt, "polyphony"),
            poly0,
            "mono polyphony mutated"
        );

        // Positive control: once a route can raise glide above zero the same
        // chevron press MUST mutate — proving the negative legs are capable
        // of detecting real mutation rather than passing vacuously.
        rt.update(|s, _| {
            super::edit(s, target, |draft| {
                let slot = draft
                    .first_free_route_slot()
                    .ok_or_else(|| "no free matrix slot".to_owned())?;
                draft.set_route_present(slot, true)?;
                draft.set_route_field(
                    slot,
                    rizz_vm::forge::modulation::RouteField::Source,
                    Some("constant"),
                )?;
                draft.set_route_field(
                    slot,
                    rizz_vm::forge::modulation::RouteField::Destination,
                    Some("glide.time"),
                )?;
                let depth_key = format!("matrix.{slot}.depth");
                let control = rizz_vm::forge::control::ScalarControl::bind(draft, &depth_key)
                    .ok_or_else(|| "missing depth control".to_owned())?;
                control.apply(draft, rizz_vm::forge::control::Gesture::SetPosition(0.75))?;
                Ok(())
            });
        });
        for _ in 0..10 {
            rt.frame(0.016);
        }
        rt.click("forge-deep-glide.trigger-forward");
        assert_ne!(
            lane_text(&rt, "forge-deep-glide.trigger-value"),
            trigger0,
            "modulated zero-base trigger must stay editable"
        );
        Ok(())
    }

    #[test]
    fn voice_frame_positions_are_consumed_at_expanded_and_compact_widths() -> anyhow::Result<()> {
        // The shared frame is the oracle: item x/y positions come from
        // rizz-vm; the implementation under test is the consumer's placement.
        for (name, view, size) in [
            (
                "voice-geom-wide",
                voice_wide_view as fn(&Studio, &mut Cx<Studio>) -> El,
                (1100., 900.),
            ),
            (
                "voice-geom-narrow",
                voice_narrow_view as fn(&Studio, &mut Cx<Studio>) -> El,
                (480., 760.),
            ),
        ] {
            let (w, h) = size;
            let (_folder, rt) = voice_fixture(name, view, size)?;
            let section = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-voice"))
                .map(|e| e.rect);
            let Some(section) = section else {
                panic!("no voice section at {w}x{h}");
            };
            let width = section[2];
            let height =
                rizz_vm::forge::voice::voice_section_required_height(width).unwrap_or(220.);
            let frame = rizz_vm::forge::voice::voice_section_frame(width, height)
                .unwrap_or_else(|e| panic!("frame rejected: {e}"));
            let area = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-voice-items"))
                .map(|e| e.rect)
                .unwrap_or_else(|| panic!("missing frame area at {w}x{h}"));
            for item in &frame.items {
                let key = format!("forge-voice-item-{}", item.key);
                let el = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                    .unwrap_or_else(|| panic!("missing item wrapper {key} at {w}x{h}"));
                let dx = (el.rect[0] - area[0] - item.bounds.x).abs();
                let dy = (el.rect[1] - area[1] - item.bounds.y).abs();
                assert!(
                    dx < 1.5 && dy < 1.5,
                    "{} at {w}x{h}: host ({}, {}) vs frame ({}, {})",
                    item.key,
                    el.rect[0] - area[0],
                    el.rect[1] - area[1],
                    item.bounds.x,
                    item.bounds.y
                );
            }
        }
        Ok(())
    }

    #[test]
    fn voice_section_modes_glide_eligibility_cancel_reopen() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-voice-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let original_patch = s.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json
            .clone();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 900.),
            (1100., 900.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 0);
        rt.frame(0.016);
        rt.frame(0.016);

        // Canonical structure: title, choices, scalars, status, all six lanes.
        for key in [
            "forge-voice",
            "forge-voice-title",
            "forge-voice-status",
            "forge-voice-items",
            "forge-voice-item-mode",
            "forge-voice-item-polyphony",
            "forge-voice-item-routing",
            "forge-voice-item-glide.time",
            "forge-voice-item-glide.trigger",
            "forge-voice-item-glide.type",
            "forge-deep-mode",
            "forge-deep-routing",
            "forge-deep-glide.trigger",
            "forge-deep-glide.type",
        ] {
            assert!(rt.find(key).is_some(), "missing cohesive element {key}");
        }
        for control in ["polyphony", "glide.time"] {
            assert!(
                rt.find(&format!("forge-tile-{control}")).is_some(),
                "missing scalar lane {control}"
            );
        }

        let choice_text = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.text)
                .unwrap_or_default()
        };
        let help_of = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.help)
                .unwrap_or_default()
        };

        // Voice mode is canonical focus stop 1: the roving anchor starts there.
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-mode") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-mode"),
            "voice mode is not the first keyboard stop"
        );

        // Canonical focus order: polyphony 2, routing 3, glide time 4,
        // glide trigger 5, glide type 6.
        let order = [
            "forge-deep-polyphony",
            "forge-deep-routing",
            "forge-deep-glide.time",
            "forge-deep-glide.trigger",
            "forge-deep-glide.type",
        ];
        for key in order {
            send(&mut rt, rune::Key::PageDown);
            assert_eq!(
                focused(&rt).as_deref(),
                Some(key),
                "focus order broken at {key}"
            );
        }

        // Mode stepping previews into the audible draft as an ordinary edit.
        for _ in 0..40 {
            if focused(&rt).as_deref() == Some("forge-deep-mode") {
                break;
            }
            send(&mut rt, rune::Key::PageUp);
        }
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-mode"));
        let mode0 = choice_text(&rt, "forge-deep-mode-value");
        assert_eq!(mode0, "Poly", "fixture does not open in Poly: {mode0:?}");
        send(&mut rt, rune::Key::Right);
        let mode1 = choice_text(&rt, "forge-deep-mode-value");
        assert_ne!(mode0, mode1, "mode lane did not step");
        assert!(
            rt.state.forge.editor.as_ref().unwrap().draft.dirty(),
            "mode stepping did not preview into the draft"
        );

        // Mono uses one shared voice: the polyphony lane explains inactivity
        // while staying reachable as latent patch state.
        let poly_help = help_of(&rt, "forge-tile-polyphony");
        assert!(
            poly_help.contains("inactive") && poly_help.contains("shared voice"),
            "polyphony lane does not explain mono inactivity: {poly_help:?}"
        );
        let status = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-voice-status"))
            .and_then(|e| e.text)
            .unwrap_or_default();
        assert!(
            status.contains("1 shared voice"),
            "status does not read the shared-voice sentence: {status:?}"
        );

        // Zero-base glide with no raising route: trigger/type lanes report
        // inactivity. Force the base to zero through the canonical draft
        // path, so the fixture state is exact regardless of preset contents.
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        rt.update(|s, _| {
            super::edit(s, target, |draft| {
                draft.set_plain("glide.time", 0.)?;
                Ok(())
            });
        });
        rt.frame(0.016);
        rt.frame(0.016);
        let trigger_help = help_of(&rt, "forge-deep-glide.trigger");
        assert!(
            trigger_help.contains("inactive while base glide is zero"),
            "trigger lane does not explain zero-base inactivity: {trigger_help:?}"
        );

        // The corrected eligibility: a route that can raise glide time keeps
        // the behavior selectors editable even while the base stays zero.
        rt.update(|s, _| {
            super::edit(s, target, |draft| {
                let slot = draft
                    .first_free_route_slot()
                    .ok_or_else(|| "no free matrix slot".to_owned())?;
                draft.set_route_present(slot, true)?;
                draft.set_route_field(
                    slot,
                    rizz_vm::forge::modulation::RouteField::Source,
                    Some("constant"),
                )?;
                draft.set_route_field(
                    slot,
                    rizz_vm::forge::modulation::RouteField::Destination,
                    Some("glide.time"),
                )?;
                let depth_key = format!("matrix.{slot}.depth");
                let control = rizz_vm::forge::control::ScalarControl::bind(draft, &depth_key)
                    .ok_or_else(|| "missing depth control".to_owned())?;
                control.apply(draft, rizz_vm::forge::control::Gesture::SetPosition(0.75))?;
                Ok(())
            });
        });
        for _ in 0..10 {
            rt.frame(0.016);
        }
        // The seeded route must actually raise the canonical travel bound,
        // or the eligibility assertions below are meaningless.
        let travel_high = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.modulation_travel("glide.time"))
            .map(|t| t.high)
            .unwrap_or_default();
        assert!(
            travel_high > 0.,
            "seeded route does not raise glide travel: high {travel_high}"
        );
        let trigger_help = help_of(&rt, "forge-deep-glide.trigger");
        assert!(
            !trigger_help.contains("inactive while base glide is zero"),
            "modulated zero-base glide still disables trigger: {trigger_help:?}"
        );
        // Reachable means keyboard-reachable: the lanes still step in
        // canonical order while the base reads zero.
        let plain_glide = rt
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.plain("glide.time"))
            .unwrap_or_default();
        assert_eq!(plain_glide, 0., "base glide drifted off zero");
        // Reachable means ring-reachable: rove to mode, then page down the
        // canonical sequence to the trigger lane.
        for _ in 0..60 {
            if focused(&rt).as_deref() == Some("forge-deep-mode") {
                break;
            }
            send(&mut rt, rune::Key::Tab);
        }
        assert_eq!(focused(&rt).as_deref(), Some("forge-deep-mode"));
        for _ in 0..4 {
            send(&mut rt, rune::Key::PageDown);
        }
        assert_eq!(
            focused(&rt).as_deref(),
            Some("forge-deep-glide.trigger"),
            "trigger lane is not keyboard-reachable under modulated zero-base glide"
        );
        let trig0 = choice_text(&rt, "forge-deep-glide.trigger-value");
        send(&mut rt, rune::Key::Right);
        let trig1 = choice_text(&rt, "forge-deep-glide.trigger-value");
        assert_ne!(
            trig0, trig1,
            "trigger lane does not step under modulated zero-base glide"
        );
        let status = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("forge-voice-status"))
            .and_then(|e| e.text)
            .unwrap_or_default();
        assert!(
            status.contains("modulated"),
            "status does not report modulated glide at zero base: {status:?}"
        );

        // Draft-only until Apply; cancel discards; reopen recalls the original.
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "preview edits leaked into the document before Apply"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .native_instrument()
                .unwrap()
                .patch_json,
            original_patch,
            "cancel mutated the document"
        );
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 0);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-voice").is_some(), "reopen lost the section");
        let mode_recalled = choice_text(&rt, "forge-deep-mode-value");
        assert_eq!(
            mode_recalled, "Poly",
            "reopen did not recall the original mode: {mode_recalled:?}"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    #[test]
    fn viz_strip_renders_for_filter_envelope_and_osc_groups() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-viz-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        assert!(rt.state.forge.editor.is_some(), "editor open");

        // Filter 1: canonical response curve strip in the tree.
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("forge-sound-page").is_some(), "sound page renders");
        assert!(
            rt.find("forge-deep-next-group").is_some(),
            "group navigation renders"
        );
        assert!(
            rt.find("forge-filter1-response").is_some(),
            "cohesive filter response renders"
        );

        // Env 2: the cohesive ADSR section renders its canonical preview.
        rt.update(|s, _| s.forge.controls.group = 6);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.find("forge-adsr2-preview").is_some(),
            "cohesive envelope preview renders"
        );

        // Osc 1: the cohesive source section renders the canonical frame
        // waveform directly.
        rt.update(|s, _| s.forge.controls.group = 1);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.find("forge-osc1-waveform").is_some(),
            "cohesive oscillator waveform renders"
        );

        // Voice has no visualization and must not reserve one.
        rt.update(|s, _| s.forge.controls.group = 0);
        rt.frame(0.016);
        assert!(rt.find("forge-viz-voice").is_none());
        let _ = std::fs::remove_dir_all(&folder.0);
        Ok(())
    }

    #[test]
    fn editor_keyboard_traversal_reaches_apply_and_cancel() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-keys-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 900., 360.),
            (900., 360.),
            Env::new(true, 1.),
        );
        rt.click("forge-edit");
        rt.frame(0.016);

        // Apply is disabled while the draft is clean, so dirty it through the
        // same edit path a knob gesture would use before walking the ring.
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        edit(&mut rt.state, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        rt.frame(0.016);
        assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());

        // Walk the whole ring; every stop must be a forge control, and both
        // Apply and Cancel must appear in the sequence.
        let mut ring = Vec::new();
        for _ in 0..40 {
            send(&mut rt, rune::Key::Tab);
            let Some(key) = focused(&rt) else { continue };
            if ring.first() == Some(&key) {
                break;
            }
            ring.push(key);
        }
        assert!(
            ring.iter().any(|k| k == "forge-apply"),
            "Apply unreachable by Tab: {ring:?}"
        );
        assert!(
            ring.iter().any(|k| k == "forge-cancel"),
            "Cancel unreachable by Tab: {ring:?}"
        );
        assert!(
            ring.iter().any(|k| k.starts_with("forge-deep-")),
            "no knob or navigation stop in the ring: {ring:?}"
        );
        assert!(
            ring.iter().all(|k| k.starts_with("forge-")),
            "focus escaped the editor surface: {ring:?}"
        );

        // Arrow stepping on a focused knob edits the draft without a click.
        let knob = ring
            .iter()
            .find(|k| k.starts_with("forge-deep-") && !k.contains("group") && !k.contains("page"))
            .cloned()
            .expect("a knob stop");
        while focused(&rt).as_deref() != Some(knob.as_str()) {
            send(&mut rt, rune::Key::Tab);
        }
        let param = knob.trim_start_matches("forge-deep-").to_owned();
        let before = rt.state.forge.editor.as_ref().unwrap().draft.value(&param);
        send(&mut rt, rune::Key::Right);
        let after = rt.state.forge.editor.as_ref().unwrap().draft.value(&param);
        assert!(before.is_some(), "{param} missing from the draft");
        assert_ne!(before, after, "arrows on {knob} did not step the draft");
        Ok(())
    }

    /// Multi-edit persistence: several draft edits must collapse into one
    /// print and one undo entry, and the applied values must survive a
    /// save/reopen round trip on the instrument's patch.
    #[test]
    fn editor_multi_edit_one_print_survives_save_reopen() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-io-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        let rev_before_edit = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 900., 360.),
            (900., 360.),
            Env::new(true, 1.),
        );
        rt.click("forge-edit");

        // Several independent draft edits across different controls.
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        edit(&mut rt.state, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        edit(&mut rt.state, target, |d| {
            d.set("filter1.resonance", serde_json::json!(0.7))
        });
        edit(&mut rt.state, target, |d| {
            d.set("glide.time", serde_json::json!(0.25))
        });
        rt.click("forge-apply");
        assert_eq!(wait(&mut rt.state)?, track);

        // One Apply — exactly one document revision of movement.
        assert_eq!(
            rt.state.song.ctl.document_revision(),
            rev_before_edit + 1,
            "multi-edit Apply must land as exactly one print"
        );

        // Save and reopen: the patch on disk carries every applied value.
        let saved = folder.0.join("Saved.rizz");
        rt.state.song.ctl.save_as(&saved)?;
        drop(rt);
        let mut s2 = Studio::new(Score::load(&saved, true)?);
        let slot = s2
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .expect("instrument must survive save/reopen");
        use rizzdaw_rune::controller::forge::patch_control;
        assert_eq!(patch_control(&slot.patch_json, "filter1.drive"), Some(0.4));
        assert_eq!(patch_control(&slot.patch_json, "glide.time"), Some(0.25));
        // A freshly reopened session carries no undo history: the applied
        // print is the document's baseline, not an undoable gesture.
        assert!(!s2.song.ctl.undo().unwrap_or(false));
        assert!(
            s2.song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .is_some(),
            "undo on a fresh session must not disturb the instrument"
        );
        drop(s2);
        Ok(())
    }

    /// Close guard: a window close with a dirty Forge draft must defer and
    /// surface guidance; only after Cancel (or Apply) may the close proceed.
    #[test]
    fn close_defers_while_draft_dirty_and_proceeds_after_cancel() -> anyhow::Result<()> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-editor-close-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.0.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        // Save so document dirtiness does not confound the draft guard: the
        // only close blocker after this point may be the Forge editor.
        let saved = folder.0.join("Saved.rizz");
        s.song.ctl.save_as(&saved)?;
        s.song.reindex();
        fn close_probe(s: &Studio, _: &mut Cx<Studio>) -> El {
            rune::col().child(fx::view(s, 900., 300.)).child(
                rune::el().key("test-close").size(60., 20.).on_press(
                    |s: &mut Studio, tx: &mut rune::Tx| {
                        let response = crate::session::close_request(s, tx);
                        CLOSE_RESPONSES.with(|r| {
                            r.borrow_mut().push(format!("{response:?}"));
                        });
                    },
                ),
            )
        }
        CLOSE_RESPONSES.with(|r| r.borrow_mut().clear());
        let mut rt = Runtime::new(s, close_probe, (900., 330.), Env::new(true, 1.));
        rt.click("forge-edit");
        rt.frame(0.016);
        // Clean draft: close is not blocked by the editor.
        rt.click("test-close");
        rt.frame(0.016);
        CLOSE_RESPONSES.with(|r| {
            assert_eq!(r.borrow().last().map(String::as_str), Some("Close"));
        });
        // Dirty draft: close must defer with guidance.
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        edit(&mut rt.state, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        rt.frame(0.016);
        rt.click("test-close");
        rt.frame(0.016);
        CLOSE_RESPONSES.with(|r| {
            assert_eq!(r.borrow().last().map(String::as_str), Some("Defer"));
        });
        assert!(
            rt.state.notice.contains("Forge"),
            "the deferral must point at the draft: {}",
            rt.state.notice
        );
        // Cancel resolves the guard; close proceeds again.
        rt.click("forge-cancel");
        rt.frame(0.016);
        rt.click("test-close");
        rt.frame(0.016);
        CLOSE_RESPONSES.with(|r| {
            assert_eq!(r.borrow().last().map(String::as_str), Some("Close"));
        });
        Ok(())
    }

    /// Compare guard: explicit entry inspects the loaded patch — the draft
    /// itself is never touched — and explicit restore returns to the editable
    /// draft with every custom edit intact and focus back at the compare entry.
    #[test]
    fn compare_inspects_loaded_patch_and_restore_returns_to_draft() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        edit(&mut s, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        assert!(s.forge.editor.as_ref().unwrap().draft.dirty());
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.frame(0.5);

        // A queued press against an older draft may not audition the newer
        // one, even when the musician has returned to exactly the same value.
        let editor = rt.state.forge.editor.as_ref().unwrap();
        let old = comparison::key(editor);
        let revision = editor.draft.edit_revision();
        rt.update(move |s, tx| {
            edit(s, target, |d| {
                d.set("filter1.drive", serde_json::json!(0.6))
            });
            edit(s, target, |d| {
                d.set("filter1.drive", serde_json::json!(0.4))
            });
            comparison::activate(s, tx, &old, revision, false);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(!rt.state.forge.editor.as_ref().unwrap().compare.comparing());

        // Explicit compare: the inspection surface appears and focus enters it.
        rt.click("forge-compare");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("forge-compare-surface")),
            "compare must mount the inspection surface"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("forge-compare-restore")),
            "restore is the first control inside the compare surface"
        );
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert!(
            editor.compare.comparing(),
            "the session is in loaded-patch inspection"
        );
        assert_eq!(
            editor.draft.value("filter1.drive"),
            Some(serde_json::json!(0.4)),
            "inspection must never mutate the draft"
        );
        assert_eq!(
            rt.state.forge.dock_cursor.as_deref(),
            Some("forge-compare-restore"),
            "entry focus lands on restore, the first control of the surface"
        );
        // The canonical diff names exactly the custom scalar change.
        let mut compare = editor.compare.clone();
        let view = compare.view(&editor.draft).expect("compare view");
        assert_eq!(view.scalar_change_count, 1);
        assert_eq!(view.changes[0].key, "filter1.drive");

        // Explicit restore: the editable draft returns with its edits intact.
        rt.click("forge-compare-restore");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("forge-compare-surface")),
            "restore exits the inspection surface"
        );
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert!(!editor.compare.comparing());
        assert_eq!(
            editor.draft.value("filter1.drive"),
            Some(serde_json::json!(0.4)),
            "restore exits inspection only — it never cancels edits"
        );
        assert!(
            editor.draft.dirty(),
            "the draft is still dirty after restore"
        );
        assert_eq!(
            rt.state.forge.dock_cursor.as_deref(),
            Some("forge-compare"),
            "restore returns focus to the compare entry"
        );
        Ok(())
    }

    /// Revision guard: a newer local edit ends the inspection because the
    /// draft is authoritative again, and a document revision change (undo)
    /// exits it as well. Cancelling while inspecting closes the session
    /// cleanly instead of stranding compare state.
    #[test]
    fn compare_exits_on_newer_edit_revision_and_cancels_cleanly() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        edit(&mut s, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.frame(0.5);
        rt.click("forge-compare");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.forge.editor.as_ref().unwrap().compare.comparing(),
            "compare entered"
        );

        // A newer local edit makes the draft authoritative again.
        edit(&mut rt.state, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.9))
        });
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            !rt.state.forge.editor.as_ref().unwrap().compare.comparing(),
            "a newer local edit must exit the inspection"
        );

        // Re-enter, then move the document revision with undo.
        rt.click("forge-compare");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.forge.editor.as_ref().unwrap().compare.comparing(),
            "compare re-entered"
        );
        rt.update(|s, _| s.run(|c| c.undo().map(|_| ())));
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            !rt.state.forge.editor.as_ref().unwrap().compare.comparing(),
            "a document revision move must exit the inspection"
        );

        Ok(())
    }

    /// Cancelling out of the inspection itself closes the session cleanly
    /// rather than stranding compare state or blocking on the phase.
    #[test]
    fn cancel_while_comparing_closes_the_session() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        edit(&mut s, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        s.layout.bottom_height_devices = 360.;
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.frame(0.5);
        rt.click("forge-compare");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.forge.editor.as_ref().unwrap().compare.comparing(),
            "compare entered before the cancel"
        );
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert!(
            rt.state.forge.editor.is_none(),
            "cancel closes the session even out of inspection"
        );
        Ok(())
    }

    /// Replacement guard: applying a browser preset over a dirty custom draft
    /// must ask instead of refusing or discarding. Cancel keeps every custom
    /// edit and returns keyboard focus to the surface the choice came from;
    /// confirmation alone replaces the draft content.
    #[test]
    fn dirty_draft_replacement_confirms_cancels_and_restores_focus() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        edit(&mut s, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        let editor = s.forge.editor.as_ref().unwrap();
        assert!(editor.draft.dirty(), "the custom edit must dirty the draft");
        let opened_name = editor.draft.name().to_owned();
        let replacement = presets::ALL
            .iter()
            .find(|p| p.name != opened_name)
            .unwrap()
            .name;
        // The realistic keyboard origin: the browser's forge rows.
        crate::browser::open_forge(&mut s);
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.frame(0.5);
        rt.update(|_, tx| tx.focus("browser-rows-viewport", false));
        rt.frame(0.016);
        assert_eq!(
            rt.presented_focus_key(),
            Some("browser-rows-viewport"),
            "focus must be seated in the browser rows before the replacement"
        );

        // The attempt neither discards nor flatly refuses: it asks.
        rt.update(|s, _| crate::browser_forge::apply(s, replacement, 0));
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("forge-replace-dialog")),
            "a replacement confirmation must mount"
        );
        // Non-vacuity for the restoration assertions below: the modal must
        // really capture the keyboard while it is open, or focus could never
        // leave the browser rows and there would be nothing to restore.
        let trapped = rt.presented_focus_key().unwrap_or_default();
        assert!(
            trapped.starts_with("forge-replace"),
            "the open dialog must trap keyboard focus inside itself, not {trapped}"
        );
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert!(
            editor.draft.dirty(),
            "an unanswered confirmation must not touch the draft"
        );
        assert_eq!(
            editor.draft.value("filter1.drive"),
            Some(serde_json::json!(0.4)),
            "the custom edit must survive the unanswered confirmation"
        );

        // Escape cancels: draft intact, focus back in the browser rows.
        key(&mut rt, rune::Key::Escape);
        rt.frame(0.016);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("forge-replace-dialog")),
            "Escape must close the confirmation"
        );
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(
            editor.draft.value("filter1.drive"),
            Some(serde_json::json!(0.4)),
            "cancel must preserve the custom edits"
        );
        assert_eq!(
            rt.presented_focus_key(),
            Some("browser-rows-viewport"),
            "cancel must restore the keyboard focus the dialog interrupted"
        );

        // Re-arm and confirm: only now does the draft carry the replacement.
        rt.update(|s, _| crate::browser_forge::apply(s, replacement, 0));
        rt.frame(0.016);
        rt.frame(0.016);
        rt.click("forge-replace-confirm");
        rt.frame(0.016);
        rt.frame(0.016);
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(
            editor.draft.name(),
            replacement,
            "confirmation alone replaces the draft content"
        );
        assert!(
            editor.draft.value("filter1.drive") != Some(serde_json::json!(0.4))
                || editor.draft.name() == replacement,
            "the replacement preset owns the draft after confirmation"
        );
        assert!(
            rt.presented_focus_key().is_some(),
            "confirmation must not strand keyboard focus"
        );
        Ok(())
    }

    #[test]
    fn live_browser_replacement_protects_open_entry_and_newer_draft() -> anyhow::Result<()> {
        let (_folder, mut rt) = voice_fixture("browser-guard", voice_wide_view, (1100., 900.))?;
        let before = rt.state.song.doc().clone();
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        let mut entry = rune::TextEdit::default();
        entry.replace_text("1.42 s");
        rt.state.forge.controls.entry = Some(("glide.time", entry));
        crate::browser_forge::apply(&mut rt.state, "Ballast", 0);
        assert!(super::super::pending(&rt.state));
        assert!(rt.state.forge.replace.is_none());
        assert_eq!(
            rt.state.forge.controls.entry.take().unwrap().1.text,
            "1.42 s"
        );
        assert!(!rt.state.forge.editor.as_ref().unwrap().dirty());

        edit(&mut rt.state, target, |draft| {
            draft.set_plain("glide.time", 1.42)
        });
        crate::browser_forge::apply(&mut rt.state, "Ballast", 0);
        assert!(rt.state.forge.replace.is_some());
        let e = rt.state.forge.editor.as_mut().unwrap();
        // A late edit must invalidate the decision, even for the same slot.
        e.draft
            .set_plain("glide.time", 1.25)
            .map_err(anyhow::Error::msg)?;
        let newer = e.draft.request().unwrap();
        rt.update(confirm_replace);
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.request(),
            Some(newer)
        );
        assert!(rt.state.forge.replace.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    /// Replacement shapes that stay silent: a clean draft on the same track
    /// still selects straight into the session, and a drop on another track
    /// while the draft is dirty still refuses outright.
    #[test]
    fn clean_draft_replacement_needs_no_confirmation() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        let slot = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id;
        let revision = s.song.ctl.document_revision();
        let target = Target {
            track,
            slot,
            revision,
        };
        open(&mut s, target, None);
        let opened_name = s.forge.editor.as_ref().unwrap().draft.name().to_owned();
        let replacement = presets::ALL
            .iter()
            .find(|p| p.name != opened_name)
            .unwrap()
            .name;
        assert!(select_for_editor(&mut s, track, replacement));
        assert!(
            s.forge.replace.is_none(),
            "a clean draft must not arm the confirmation"
        );
        assert_eq!(
            s.forge.editor.as_ref().unwrap().draft.name(),
            replacement,
            "the clean path still selects directly into the session"
        );
        Ok(())
    }

    /// Regeneration utility for capture fixtures: builds a project whose first
    /// track carries a verified Forge instrument, so headless `--tree`/`--snap`
    /// captures can open the real patch editor. Ignored in gates; run with
    /// `cargo test --bin studio forge_fixture -- --ignored` when the fixture
    /// needs rebuilding.
    #[test]
    #[ignore = "fixture regeneration utility"]
    fn forge_fixture() -> anyhow::Result<()> {
        let folder = std::env::temp_dir().join("rune-forge-fixture");
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder)?;
        let path = folder.join("Song.rizz");
        Controller::create(&path)?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.join("note.mid");
        fs::write(&midi,b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        start_compat_print(&mut s, track)?;
        assert_eq!(wait(&mut s)?, track);
        let fixture = folder.join("Fixture.rizz");
        s.song.ctl.save_as(&fixture)?;
        assert!(
            s.song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .is_some()
        );
        println!("fixture written to {}", fixture.display());
        fs::remove_file(midi)?;
        Ok(())
    }

    #[test]
    fn audition_rechecks_transport_and_owner_after_editor_poll() -> anyhow::Result<()> {
        let (_folder, mut s, track) = instrument()?;
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        let s = &mut rt.state;
        let mut tx = rune::Tx::default();
        let mut info = s.song.ctl.telemetry();
        assert!(info.null_audio && !info.device_lost && !info.status.fault_reset);
        // Simulate a previously healthy UI mirror. The controller stays on
        // the silent driver; claiming the player never opens a device.
        s.null = false;
        s.null_explicit = false;
        let claim = |s: &mut Studio| {
            let a = &mut s.forge.editor.as_mut().unwrap().audition;
            a.claim_test_player();
            assert!(a.output_requested());
        };
        let requested = |s: &Studio| s.forge.editor.as_ref().unwrap().audition.output_requested();
        claim(s);
        crate::poll(s, 0.016, &mut tx);
        assert!(
            !requested(s),
            "current null snapshot overrides the old UI mirror"
        );
        info.null_audio = false;
        for (loss, fault) in [(true, false), (false, true)] {
            claim(s);
            info.device_lost = loss;
            info.status.fault_reset = fault;
            crate::forge::poll_audition(s, &mut tx, Some(&info));
            assert!(!requested(s));
        }
        claim(s);
        crate::forge::poll_audition(s, &mut tx, None);
        assert!(!requested(s));
        info.status.fault_reset = false;
        claim(s);
        crate::forge::poll_audition(s, &mut tx, Some(&info));
        assert!(requested(s), "healthy snapshot preserves the player");
        crate::forge::poll(s, &mut tx);
        assert!(s.forge.editor.as_ref().unwrap().current(s));
        s.song.ctl.rename_track(track, "Changed between polls")?;
        assert!(!s.forge.editor.as_ref().unwrap().current(s));
        crate::forge::poll_audition(s, &mut tx, Some(&info));
        assert!(!requested(s), "stale editor must not keep its player");
        assert!(!s.forge.editor.as_ref().unwrap().audition.enabled());
        Ok(())
    }

    #[test]
    fn audition_renders_settled_edits_against_the_clip_score() -> anyhow::Result<()> {
        let (_folder, mut s, _track) = instrument()?;
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        rt.update(|s, _| s.forge.controls.group = 3);
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .forge
                .editor
                .as_ref()
                .map(|e| e.audition.generation),
            Some(0),
            "opening the editor never audition anything by itself"
        );

        // A committed exact entry is a settled draft edit; the audition worker
        // must extract the genuine clip score and finish one render.
        rt.click("forge-deep-filter1.cutoff");
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        let text = rune::KeyEvent::from(rune::Key::Text("995".into()));
        rt.key(text.clone());
        rt.key_up(text);
        rt.frame(0.016);
        let commit = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(commit.clone());
        rt.key_up(commit);
        rt.frame(0.016);
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.draft.dirty()),
            "the entry edit must dirty the draft"
        );

        // Settle and render are wall-clock; pump frames while real time passes.
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        loop {
            rt.frame(0.016);
            let done = rt
                .state
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.audition.generation >= 1 && e.audition.in_flight == 0);
            if done || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let first = rt.state.forge.editor.as_ref().unwrap().audition.generation;
        assert!(first >= 1, "a settled edit must queue a speculative render");
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().audition.in_flight,
            0,
            "the render completed"
        );
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .audition
                .status()
                .is_none(),
            "score extraction and render produced no error"
        );

        // The isolated driver still renders the real score, but must not
        // request the separate looping player, even before headless suppression.
        assert!(rt.state.null && rt.state.song.ctl.telemetry().null_audio);
        assert!(
            !rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .audition
                .output_requested()
        );

        // A second settled edit must queue a second generation: extraction
        // failure would have closed the session terminally after the first.
        rt.click("forge-deep-filter1.cutoff");
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        let text = rune::KeyEvent::from(rune::Key::Text("1200".into()));
        rt.key(text.clone());
        rt.key_up(text);
        rt.frame(0.016);
        let commit = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(commit.clone());
        rt.key_up(commit);
        rt.frame(0.016);
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        loop {
            rt.frame(0.016);
            let done = rt
                .state
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.audition.generation > first && e.audition.in_flight == 0);
            if done || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(
            rt.state.forge.editor.as_ref().unwrap().audition.generation > first,
            "the session stays live across edits, so extraction never failed"
        );

        // On a machine with a real output device the playback half of the
        // contract must hold too: the speculative render reaches the speakers
        // through the independent audition stream. Headless machines skip
        // this half; the render pipeline above is environment-independent.
        use cpal::traits::{DeviceTrait, HostTrait};
        if std::env::var_os("RIZZ_TEST_HEADLESS").as_deref() == Some(std::ffi::OsStr::new("1")) {
            eprintln!("headless: physical audition output not assessed");
        } else if cpal::default_host()
            .default_output_device()
            .and_then(|d| d.default_output_config().ok())
            .is_some()
        {
            assert_eq!(
                rt.state
                    .forge
                    .editor
                    .as_ref()
                    .unwrap()
                    .audition
                    .output_status(),
                None,
                "playback through the audition stream must succeed on a real device"
            );
        }
        Ok(())
    }

    /// The morning-order proof chain, end to end: a settled draft edit renders
    /// through the audible audition pipeline, the Apply lands as exactly one
    /// undoable print whose document patch renders bit-identically to what the
    /// musician heard, undo/redo move the patch both ways, save/reopen keeps
    /// it, and a stale scalar transaction cannot overwrite a newer draft.
    #[test]
    fn audition_apply_undo_reopen_matching_audio_and_stale_cancel() -> anyhow::Result<()> {
        use rizz_vm::forge::control::{Gesture as ScalarGesture, ScalarTransaction};
        use rizzdaw_rune::controller::forge::patch_control;

        let (_folder, mut s, track) = instrument()?;
        let device = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.id)
            .expect("forge instrument present");
        let preset_cutoff = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .and_then(|slot| patch_control(&slot.patch_json, "filter1.cutoff"));
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.click("forge-edit");
        rt.frame(0.016);
        let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
        let rev_before = rt.state.song.ctl.document_revision();

        // A committed draft edit settles and queues a speculative render.
        edit(&mut rt.state, target, |d| {
            d.set("filter1.cutoff", serde_json::json!(0.42))
        });
        rt.frame(0.016);
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        loop {
            rt.frame(0.016);
            let done = rt
                .state
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.audition.generation >= 1 && e.audition.in_flight == 0);
            if done || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.audition.generation >= 1),
            "audible audition: the settled edit produced a speculative render"
        );

        // Matching audio, first half: what the audition pipeline rendered is
        // the canonical preview serialization of this exact draft.
        let preview_json = {
            let e = rt.state.forge.editor.as_ref().unwrap();
            String::from_utf8(
                e.draft
                    .preview()
                    .to_bounded_json()
                    .map_err(anyhow::Error::msg)?,
            )
            .expect("preview is utf8")
        };
        let doc_snapshot = rt.state.song.doc().clone();
        let heard =
            super::super::audition::offline_render(&doc_snapshot, track, device, &preview_json)
                .map_err(anyhow::Error::msg)?;
        assert!(
            heard.channel(0).iter().any(|x| x.abs() > 1e-4),
            "the audition render is audible, not silence"
        );

        // Apply: exactly one undoable print.
        rt.click("forge-apply");
        assert_eq!(wait(&mut rt.state)?, track);
        assert_eq!(
            rt.state.song.ctl.document_revision(),
            rev_before + 1,
            "Apply lands as exactly one document revision"
        );
        let applied_patch = rt
            .state
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.patch_json.clone())
            .expect("instrument survives apply");
        assert_eq!(
            patch_control(&applied_patch, "filter1.cutoff"),
            Some(0.42),
            "the applied document carries the auditioned value"
        );

        // Matching audio, second half: the post-Apply document patch renders
        // bit-identically to what the musician heard in audition.
        let doc_after = rt.state.song.doc().clone();
        let printed =
            super::super::audition::offline_render(&doc_after, track, device, &applied_patch)
                .map_err(anyhow::Error::msg)?;
        assert_eq!(
            heard.channel(0),
            printed.channel(0),
            "left channel: applied print must match the audition bit for bit"
        );
        assert_eq!(
            heard.channel(1),
            printed.channel(1),
            "right channel: applied print must match the audition bit for bit"
        );

        // Undo moves the patch back to the preset state, redo forward again.
        assert!(rt.state.song.ctl.undo()?);
        let reverted = rt
            .state
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .and_then(|slot| patch_control(&slot.patch_json, "filter1.cutoff"));
        assert_eq!(
            reverted, preset_cutoff,
            "undo restores the pre-Apply patch value"
        );
        assert!(rt.state.song.ctl.redo()?);
        let forward = rt
            .state
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .and_then(|slot| patch_control(&slot.patch_json, "filter1.cutoff"));
        assert_eq!(forward, Some(0.42), "redo restores the applied value");

        // Save/reopen: the applied print persists as the document baseline.
        let saved = _folder.0.join("Reopened.rizz");
        rt.state.song.ctl.save_as(&saved)?;
        drop(rt);
        let s2 = Studio::new(Score::load(&saved, true)?);
        let reopened = s2
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .and_then(|slot| patch_control(&slot.patch_json, "filter1.cutoff"));
        assert_eq!(reopened, Some(0.42), "save/reopen keeps the applied value");
        drop(s2);

        // Stale cancellation: a transaction captured before an external edit
        // must refuse to change or cancel into the newer draft, and the newer
        // draft state survives untouched.
        let (_folder2, mut s3, _track3) = instrument()?;
        s3.song.reindex();
        let mut rt3 = Runtime::new(
            s3,
            |s, _: &mut Cx<Studio>| fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt3.poll = Some(crate::poll);
        rt3.click("forge-edit");
        rt3.frame(0.016);
        let target3 = rt3.state.forge.editor.as_ref().unwrap().draft.target();
        let mut tx = rt3
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| ScalarTransaction::begin(&e.draft, "filter1.cutoff"))
            .expect("transaction begins on a bound scalar");
        // The gesture writes once, then an external edit lands mid-gesture.
        edit(&mut rt3.state, target3, |d| {
            tx.change(d, ScalarGesture::SetPosition(0.3))
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        edit(&mut rt3.state, target3, |d| {
            d.set("filter1.cutoff", serde_json::json!(0.9))
        });
        let mut stale_change_rejected = false;
        edit(&mut rt3.state, target3, |d| {
            if tx.change(d, ScalarGesture::SetPosition(0.5)).is_err() {
                stale_change_rejected = true;
            }
            Ok(())
        });
        assert!(stale_change_rejected, "stale change is rejected");
        let mut cancel_rejected = false;
        edit(&mut rt3.state, target3, |d| {
            if tx.cancel(d).is_err() {
                cancel_rejected = true;
            }
            Ok(())
        });
        assert!(cancel_rejected, "stale cancellation is rejected");
        let surviving = rt3
            .state
            .forge
            .editor
            .as_ref()
            .and_then(|e| e.draft.value("filter1.cutoff"))
            .and_then(|v| v.as_f64());
        assert_eq!(
            surviving,
            Some(0.9),
            "the newer draft state survives the rejected cancellation"
        );
        Ok(())
    }

    /// WI-WIRE-19 consumer proof: the RE-INTEROP-13 via-depth interchange
    /// fixture loads through the Studio print binding, decodes its wire depth
    /// override exactly once in both the draft binding (0.75 -> canonical 0.5)
    /// and the audition/print engine binding, and a commit/reopen round-trip
    /// re-decodes to the identical canonical depth — never the 0.0 of the
    /// double-expansion chain — with the stored wire bytes untouched.
    #[test]
    fn via_depth_fixture_decodes_once_through_draft_and_audition_and_survives_reopen()
    -> anyhow::Result<()> {
        const VIA_DEPTH_PATCH: &str = include_str!(
            "../../../../../docs/handoff/forge-interchange-corpus/positive/via-depth.patch.json"
        );
        let (_folder, mut s, track) = instrument()?;

        // Load the interchange input through the Studio's canonical patch
        // write path: a wholesale replacement draft commit, enforced against
        // the live document binding.
        let fixture: serde_json::Value = serde_json::from_str(VIA_DEPTH_PATCH)?;
        let target = {
            let slot = s
                .song
                .doc()
                .track(track)
                .and_then(|t| t.native_instrument())
                .expect("factory instrument");
            Target {
                track,
                slot: slot.id,
                revision: s.song.ctl.document_revision(),
            }
        };
        s.song.ctl.start_forge_edit(
            track,
            ForgeEdit::ApplyDraft(rizz_vm::forge::Request {
                target,
                body: fixture.clone(),
                replace: true,
                last_touched: None,
                grit: None,
            }),
        )?;
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();

        // The print pipeline stores the patch in wire form: the override is
        // not pre-decoded into storage.
        let stored = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.patch_json.clone())
            .expect("instrument survives the load print");
        let stored_json: serde_json::Value = serde_json::from_str(&stored)?;
        assert_eq!(
            stored_json["set"]["matrix.2.depth"],
            serde_json::json!(0.75),
            "the wire override value is stored undecoded"
        );
        assert_eq!(
            stored_json["set"]["macro8"],
            serde_json::json!(0.65),
            "the macro wire value survives the load"
        );
        assert_eq!(
            stored_json["route"].as_array().map(Vec::len),
            Some(1),
            "the single route survives the load"
        );

        // Draft binding: reopening the session over the stored bytes decodes
        // the override exactly once — canonical depth 0.5, never 0.0 (the
        // reconvert-as-wire chain) and never the -0.5 route-entry depth the
        // override replaces. The print advanced the document revision, so the
        // session target is rebound against the current document.
        let target = Target {
            revision: s.song.ctl.document_revision(),
            ..target
        };
        open(&mut s, target, None);
        let editor = s
            .forge
            .editor
            .as_ref()
            .unwrap_or_else(|| panic!("editor opens: {}", s.notice));
        let rows = editor.draft.routes_to("osc2.pos");
        assert_eq!(rows.len(), 1, "exactly one route feeds osc2.pos");
        let row = rows[0];
        assert_eq!(row.slot, 2);
        assert_eq!(row.source, "env3");
        assert_eq!(row.via, Some("macro8"), "the via assignment is retained");
        assert_eq!(
            row.depth, 0.5,
            "wire 0.75 decodes exactly once to canonical 0.5"
        );
        assert_eq!(
            row.base_depth, -0.5,
            "the route-entry depth is preserved as the base"
        );
        assert!(row.depth_overridden, "the wire override occupies the slot");

        // Audition binding: the same bytes expand through the engine binder
        // the audition and print workers share — canonical route fields match
        // the corpus expectation exactly.
        let mut banks = rizz_engine::forge_patch::RecipeBanks::default();
        let patch = banks.bind(&stored).map_err(anyhow::Error::msg)?;
        let route = patch.routes[1].expect("slot 2 occupied");
        assert_eq!(route.depth, 0.5, "engine decode matches the draft decode");
        assert!(
            matches!(route.via, Some(rizz_dsp::forge::matrix::Source::Macro(8))),
            "engine retains the via assignment"
        );
        assert!(
            matches!(route.source, rizz_dsp::forge::matrix::Source::Env(3)),
            "engine retains the source assignment"
        );
        assert_eq!(
            Some(route.dest),
            rizz_dsp::forge::params::V1::destination("osc2.pos")
        );
        assert_eq!(patch.macros[7], 0.65, "macro8 expands at wire value");

        // Commit an independent scalar edit through the draft, then reopen:
        // the round-trip must not re-encode the override. A canonical value
        // stored as wire would re-decode to 2*0.5-1 = 0.0 — the exact
        // double-expansion failure this row exists to exclude.
        let target = s.forge.editor.as_ref().unwrap().draft.target();
        edit(&mut s, target, |d| {
            d.set("filter1.drive", serde_json::json!(0.4))
        });
        apply(&mut s, target);
        assert!(
            s.song.ctl.forge_edit_active(),
            "the commit starts a print: {}",
            s.notice
        );
        assert_eq!(wait(&mut s)?, track);
        s.song.reindex();
        assert!(
            s.forge.editor.is_none(),
            "the session closes over its own print"
        );

        let committed = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.patch_json.clone())
            .expect("instrument survives the commit print");
        let committed_json: serde_json::Value = serde_json::from_str(&committed)?;
        assert_eq!(
            committed_json["set"]["matrix.2.depth"],
            serde_json::json!(0.75),
            "the commit round-trip leaves the wire override byte-identical"
        );

        let target = Target {
            revision: s.song.ctl.document_revision(),
            ..target
        };
        open(&mut s, target, None);
        let editor = s.forge.editor.as_ref().expect("editor reopens");
        let rows = editor.draft.routes_to("osc2.pos");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].depth, 0.5,
            "reopened depth is the decode-once 0.5, never the double-expansion 0.0"
        );
        assert_eq!(rows[0].via, Some("macro8"));
        assert_eq!(
            editor.draft.value("filter1.drive").and_then(|v| v.as_f64()),
            Some(0.4),
            "the independent edit rides along identically"
        );
        let mut banks = rizz_engine::forge_patch::RecipeBanks::default();
        let patch = banks.bind(&committed).map_err(anyhow::Error::msg)?;
        assert_eq!(
            patch.routes[1].map(|r| r.depth),
            Some(0.5),
            "the engine re-expansion is decode-once identical"
        );
        Ok(())
    }

    /// WI-WIRE-19 negative: a matrix depth override naming a slot no route
    /// occupies is rejected by the Studio binding — the patch is never
    /// rewritten and the document never moves.
    #[test]
    fn inactive_matrix_depth_override_is_rejected_without_rewriting_the_patch() -> anyhow::Result<()>
    {
        const INACTIVE_OVERRIDE: &str = include_str!(
            "../../../../../docs/handoff/forge-interchange-corpus/negative/route-loss-inactive-override.patch.json"
        );
        let (_folder, mut s, track) = instrument()?;
        let before = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.patch_json.clone())
            .expect("factory instrument");
        let revision = s.song.ctl.document_revision();
        let fixture: serde_json::Value = serde_json::from_str(INACTIVE_OVERRIDE)?;
        let target = {
            let slot = s
                .song
                .doc()
                .track(track)
                .and_then(|t| t.native_instrument())
                .expect("factory instrument");
            Target {
                track,
                slot: slot.id,
                revision,
            }
        };
        let result = s.song.ctl.start_forge_edit(
            track,
            ForgeEdit::ApplyDraft(rizz_vm::forge::Request {
                target,
                body: fixture,
                replace: true,
                last_touched: None,
                grit: None,
            }),
        );
        assert!(
            result.is_err(),
            "an override on a slotless matrix index must be rejected"
        );
        let after = s
            .song
            .doc()
            .track(track)
            .and_then(|t| t.native_instrument())
            .map(|slot| slot.patch_json.clone())
            .expect("instrument survives the rejection");
        assert_eq!(after, before, "the patch is never rewritten");
        assert_eq!(
            s.song.ctl.document_revision(),
            revision,
            "the document never moves"
        );
        assert!(
            !s.song.ctl.forge_edit_active(),
            "no print is left in flight"
        );
        Ok(())
    }

    /// WI-STACK-53: the canonical unison lane display mounts in the native
    /// editor — beside the primary row when expanded, full-width below the
    /// tuning rows when compact — carrying identical canonical labels in both
    /// layouts. Zero detune centres every lane at +0.00 ct; spread keeps the
    /// stereo positions distinct.
    #[test]
    fn osc1_unison_stack_display_labels_compact_and_full() -> anyhow::Result<()> {
        fn view_1100(s: &Studio, _: &mut Cx<Studio>) -> El {
            fx::view(s, 1100., 900.)
        }
        fn view_520(s: &Studio, _: &mut Cx<Studio>) -> El {
            fx::view(s, 520., 900.)
        }

        fn a11y_node<'a>(tree: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
            if tree["key"].as_str() == Some(key) {
                return Some(tree);
            }
            tree["children"]
                .as_array()?
                .iter()
                .find_map(|child| a11y_node(child, key))
        }

        fn probe(
            view: fn(&Studio, &mut Cx<Studio>) -> El,
            width: f32,
        ) -> anyhow::Result<(serde_json::Value, String, [f32; 4], [f32; 4])> {
            let (_folder, s, _track) = instrument()?;
            let mut rt = Runtime::new(s, view, (width, 900.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            rt.click("forge-edit");
            rt.frame(0.016);
            rt.update(|s, _| s.forge.controls.group = 1);
            rt.frame(0.016);
            // Zero detune, five lanes, maximum spread.
            let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
            rt.update(|s, _| {
                edit(s, target, |d| {
                    d.set("osc1.unison", serde_json::json!(5))?;
                    d.set("osc1.detune", serde_json::json!(0.0))?;
                    d.set("osc1.spread", serde_json::json!(1.0))
                });
            });
            rt.frame(0.016);
            rt.frame(0.016);
            let tree = rt.accessibility_json();
            let section = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-osc1"))
                .map(|e| e.rect)
                .expect("oscillator section mounted");
            let stack = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-osc1-stack"))
                .map(|e| e.rect)
                .expect("unison stack display mounted");
            let caption = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("forge-osc1-stack-caption"))
                .and_then(|e| e.text)
                .unwrap_or_default();
            Ok((tree, caption, section, stack))
        }

        let (tree_full, caption_full, section_full, stack_full) = probe(view_1100, 1100.)?;
        let (tree_compact, caption_compact, section_compact, stack_compact) =
            probe(view_520, 520.)?;

        // Canonical labels are identical across both layouts.
        assert_eq!(
            caption_full, "5 lanes · vertical ±100 ct · horizontal stereo spread",
            "expanded caption: {caption_full}"
        );
        assert_eq!(
            caption_compact, caption_full,
            "compact and full layouts carry identical canonical labels"
        );
        for (tree, layout) in [(&tree_full, "expanded"), (&tree_compact, "compact")] {
            let node = a11y_node(tree, "forge-osc1-stack")
                .unwrap_or_else(|| panic!("stack node present in {layout}"));
            assert_eq!(
                node["name"].as_str(),
                Some("Oscillator 1 unison stack display"),
                "{layout} label"
            );
            let help = node["description"].as_str().unwrap_or_default();
            assert!(
                help.contains("base patch values before time-varying modulation"),
                "{layout} help carries the canonical contract"
            );
            // Zero detune: every lane reads +0.00 ct.
            for lane in 1..=5 {
                assert!(
                    help.contains(&format!("lane {lane}: +0.00 ct")),
                    "{layout} lane {lane} zero-detune tuning text missing: {help}"
                );
            }
            // Maximum spread: the outer lanes read as hard stereo positions
            // and the centre lane stays centred — positions are distinct.
            assert!(
                help.contains("lane 1: +0.00 ct, L 100%"),
                "{layout}: {help}"
            );
            assert!(
                help.contains("lane 5: +0.00 ct, R 100%"),
                "{layout}: {help}"
            );
            assert!(
                help.contains("lane 3: +0.00 ct, centre"),
                "{layout}: {help}"
            );
        }

        // Canonical placement: expanded beside the primary row inside the
        // section; compact full-width below the tuning rows.
        assert!(
            stack_full[0] > section_full[0] + 200.,
            "expanded stack sits beside the primary controls: {stack_full:?}"
        );
        assert!(
            (stack_compact[2] - section_compact[2]).abs() < 1.,
            "compact stack spans the full section width: {stack_compact:?} vs {section_compact:?}"
        );
        assert!(
            stack_compact[0] - section_compact[0] < 1.,
            "compact stack is flush with the section edge"
        );
        assert_eq!(
            stack_compact[3], 52.,
            "compact stack takes the canonical height"
        );
        Ok(())
    }
}
