//! Project → Forge. A local editor may outlive a selection, but can only
//! publish to the original track, slot, editor revision and project folder.
use crate::{
    Session,
    media::{PatchOutcome, PatchTicket},
};
use rizz_core::{DeviceId, Document, Track, TrackId};
use rizz_dsp::forge::{presets, recipes};
use rizz_ui::{
    UiModel,
    views::forge::Editor,
    vm::forge::{
        Action, Draft, Inputs, Mapping, Preset, Target,
        analysis::Frames,
        lfo::{LfoRateContext, LfoTransportState},
    },
};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    thread::JoinHandle,
};

#[cfg(test)]
pub(super) mod tests;

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    library: Option<Vec<Preset>>,
    loading: Option<JoinHandle<Result<Vec<Preset>, String>>>,
    load_failed: bool,
    requested: Option<(Binding, TrackId, &'static str)>,
    loaded: Option<&'static str>,
    editor: Editor,
    entry: Option<Entry>,
    scope: Scope,
    message: String,
}

struct Binding {
    original: Weak<Document>,
    epoch: u64,
    path: PathBuf,
    revision: u64,
}

struct Entry {
    binding: Binding,
    convert: bool,
    draft: Draft,
    pending: Option<PatchTicket>,
}

fn library() -> Result<Vec<Preset>, String> {
    presets::ALL
        .iter()
        .map(|p| {
            let patch = serde_json::from_str(&p.patch_json()).map_err(|e| e.to_string())?;
            let mappings = if p.has_macros() {
                presets::MACROS
                    .into_iter()
                    .zip(["lfo1.sync", "matrix.1.depth", "filter1.drive", "osc1.pos"])
                    .map(|(label, key)| Mapping {
                        label: label.into(),
                        key: key.into(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Ok(Preset {
                name: p.name.into(),
                patch,
                mappings,
            })
        })
        .collect()
}

fn synth_track(track: &Track) -> bool {
    !track.clips().is_empty()
        && track.clips().len() <= 256
        && track.clips().iter().all(|c| {
            c.passthrough()
                .as_json()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .is_some_and(|v| {
                    v["org.rizzdaw.pattern"]["instrument"] == "synth"
                        && v.get(rizz_engine::forge_score::KEY).is_none()
                })
        })
}

impl Binding {
    fn new(s: &Session) -> Result<Self, String> {
        let path = s
            .project_path()
            .ok_or("Save this project first. Forge keeps its audio beside the project.")?
            .to_owned();
        if s.read_only() {
            return Err("Open an editable project to use Forge.".into());
        }
        Ok(Self {
            path,
            epoch: s.studio_epoch(),
            original: Arc::downgrade(s.document()),
            revision: s.edit_generation().ok_or("Editor revision unavailable")?,
        })
    }

    fn current(&self, s: &Session) -> bool {
        self.epoch == s.studio_epoch()
            && Some(self.path.as_path()) == s.project_path()
            && s.edit_generation() == Some(self.revision)
            && self.original.as_ptr() == Arc::as_ptr(s.document())
    }
}

impl Entry {
    fn new(s: &Session, owner: TrackId, presets: &[Preset]) -> Result<Self, String> {
        let binding = Binding::new(s)?;
        let track = s
            .document()
            .track(owner)
            .ok_or("Select a synth track in the arrangement.")?;
        rizz_engine::freeze::ensure_editable(track)?;
        let revision = binding.revision;
        let (draft, convert) = if let Some(slot) = track.native_instrument() {
            if !slot.enabled {
                return Err("Enable the Forge instrument first.".into());
            }
            let patch = serde_json::from_str(&slot.patch_json).map_err(|e| e.to_string())?;
            (
                Draft::new(
                    Target {
                        track: owner,
                        slot: slot.id,
                        revision,
                    },
                    patch,
                )?,
                false,
            )
        } else {
            if crate::media::freeze::forge::present(track) {
                return Err("Compatibility playback. Use Project → Open trusted Forge project… for a trusted local song.".into());
            }
            if !synth_track(track) {
                return Err("Choose a dedicated track containing editable synth clips.".into());
            }
            let default = presets
                .iter()
                .find(|p| p.name == rizzdaw_cli::forge_edit::WOBBLE)
                .ok_or("Missing factory preset")?;
            let mut draft = Draft::new(
                Target {
                    track: owner,
                    slot: DeviceId::new(),
                    revision,
                },
                default.patch.clone(),
            )?;
            draft.select(default)?;
            (draft, true)
        };
        Ok(Self {
            binding,
            convert,
            draft,
            pending: None,
        })
    }

    fn current(&self, s: &Session) -> bool {
        self.binding.current(s) && self.draft.target().revision == self.binding.revision
    }
}

// Build only the selected oscillator's recipe, with one outstanding job
// across preset changes. Never show a stale table under a different name.
#[derive(Default)]
struct Scope {
    frames: Option<Frames>,
    worker: Option<JoinHandle<Frames>>,
    position: Option<f32>,
    samples: Vec<f32>,
}

impl Scope {
    fn preview(&mut self, ctx: &egui::Context, d: &Draft) -> &[f32] {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(job) = self.worker.take()
        {
            self.frames = job.join().ok();
            self.position = None;
        }
        let Some(recipe) = d
            .value("osc1.table")
            .as_ref()
            .and_then(Value::as_str)
            .and_then(recipes::find)
        else {
            return &[];
        };
        if let Some(frames) = self.frames.as_ref().filter(|f| f.name == recipe.name) {
            let x = d.plain("osc1.pos").unwrap_or_default() as f32;
            if self.position != Some(x) {
                self.position = Some(x);
                self.samples = frames.samples(x);
            }
            &self.samples
        } else {
            if self.worker.is_none() {
                let ctx = ctx.clone();
                self.worker = std::thread::Builder::new()
                    .name("forge-scope".into())
                    .spawn(move || {
                        let frames = Frames::build(recipe);
                        ctx.request_repaint();
                        frames
                    })
                    .ok();
            }
            &[]
        }
    }
}

impl Panel {
    /// Local edits aren't part of Session history. Keep guarding them across
    /// unrelated edits, Undo and Save As, but never across a document reset.
    pub(crate) fn guard_replacement(&self, s: &Session) -> Result<(), String> {
        if self.entry.as_ref().is_some_and(|entry| {
            entry.binding.epoch == s.studio_epoch()
                && entry.draft.dirty()
                && !matches!(
                    entry.pending.as_ref().and_then(|t| t.get()),
                    Some(PatchOutcome::Published)
                )
        }) {
            return Err(
                "Resolve your draft in Project → Forge before replacing or closing this project."
                    .into(),
            );
        }
        Ok(())
    }

    fn close(&mut self) {
        self.open = false;
        self.requested = None;
        self.loaded = None;
        self.load_failed = false;
        if let Some(ticket) = self.entry.take().and_then(|entry| entry.pending) {
            let _ = ticket.set(PatchOutcome::Cancelled);
        }
        self.message.clear();
    }

    pub(crate) fn cancel_requested(&mut self) {
        if self.requested.take().is_some() && self.entry.is_none() {
            self.close();
        }
    }

    pub(crate) fn take_loaded(&mut self) -> Option<&'static str> {
        self.loaded.take()
    }

    // Keep the draft in place. A completion can only affect its own entry,
    // even if another project has identical track, slot and revision IDs.
    fn resolve_apply(&mut self, s: &Session) {
        let Some(entry) = self.entry.as_mut() else {
            return;
        };
        if entry.binding.epoch != s.studio_epoch() {
            self.close();
            return;
        }
        let Some(ticket) = entry.pending.as_ref() else {
            return;
        };
        match ticket.get() {
            Some(PatchOutcome::Failed(error)) if entry.current(s) && !s.read_only() => {
                self.message =
                    format!("Apply failed · {error}. Your draft is intact. Choose Apply to retry.");
                entry.pending = None;
            }
            None if entry.current(s) => (),
            Some(PatchOutcome::Published) => self.close(),
            _ => {
                let _ = ticket.set(PatchOutcome::Cancelled);
                entry.pending = None;
                self.message = "Apply was cancelled. Your Forge draft is still here.".into();
            }
        }
    }

    /// Browser activation opens a draft only, even when the library is warm.
    pub(crate) fn choose_preset(&mut self, s: &Session, owner: TrackId, name: &'static str) {
        self.resolve_apply(s);
        self.open = true;
        if self.guard_replacement(s).is_err() {
            self.message = "Apply or cancel the current draft before loading another sound.".into();
            return;
        }
        self.requested = None;
        match Binding::new(s) {
            Ok(binding) => {
                self.requested = Some((binding, owner, name));
                self.load_failed = false;
                self.message.clear();
            }
            Err(message) => self.message = message,
        }
    }

    fn load_requested(&mut self, s: &Session) -> Result<(), String> {
        let Some((binding, owner, name)) = self.requested.take() else {
            return Ok(());
        };
        if self.guard_replacement(s).is_err()
            || !binding.current(s)
            || s.is_saving()
            || s.media.importing()
            || s.recovery_path().is_some()
        {
            return Err("The project changed. Choose the preset again.".into());
        }
        let presets = self.library.as_deref().ok_or("Missing Forge library")?;
        let preset = presets
            .iter()
            .find(|p| p.name == name)
            .ok_or("Missing factory sound")?;
        let mut entry = Entry::new(s, owner, presets)?;
        entry.draft.select(preset)?;
        self.entry = Some(entry);
        self.loaded = Some(name);
        self.editor = Editor::default();
        self.message.clear();
        Ok(())
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, s: &mut Session) {
        if let Some((_, owner, _)) = &self.requested
            && (ctx.input(|i| {
                !i.focused || i.key_pressed(egui::Key::Escape) || i.viewport().close_requested()
            }) || ctx.memory(|m| m.top_modal_layer().is_some())
                || s.rack_draft_pending(ctx, *owner))
        {
            self.cancel_requested();
        }
        self.resolve_apply(s);
        if !self.open {
            self.close();
            return;
        }
        let mut open = true;
        egui::Window::new("Forge instrument")
            .open(&mut open)
            .default_size([1040., 644.])
            .resizable(true)
            .show(ctx, |ui| {
                if !self.message.is_empty() {
                    ui.colored_label(rizz_ui::theme::WARNING, &self.message);
                }
                if let Err(message) = self.ui(ui, s) {
                    if self.library.is_none() {
                        self.load_failed = true;
                        self.requested = None;
                    }
                    self.message = message;
                    ctx.request_repaint();
                }
            });
        if !open {
            self.close();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, s: &mut Session) -> Result<(), String> {
        if self.library.is_none() {
            if self.load_failed {
                if !ui.button("Retry loading Forge library").clicked() {
                    return Ok(());
                }
                self.message.clear();
                self.load_failed = false;
            }
            if self.loading.is_none() {
                self.loading = Some(
                    std::thread::Builder::new()
                        .name("forge-library".into())
                        .spawn(library)
                        .map_err(|e| e.to_string())?,
                );
            }
            if !self.loading.as_ref().is_some_and(JoinHandle::is_finished) {
                ui.weak("Loading Forge presets…");
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
                return Ok(());
            }
            let worker = self.loading.take().ok_or("Missing Forge library job")?;
            self.library = Some(
                worker
                    .join()
                    .map_err(|_| "Forge library worker stopped")??,
            );
        }
        self.load_requested(s)?;
        let presets = self.library.as_deref().unwrap_or_default();
        if let Some(entry) = &self.entry
            && !entry.current(s)
        {
            if entry.draft.dirty() {
                ui.heading("Project changed · Forge draft retained");
                ui.label("This draft cannot be applied to the changed project. Copy its settings before discarding or closing Forge. No project edits will be replaced.");
                ui.strong(entry.draft.name());
                if let Some(request) = entry.draft.request() {
                    if let Some(grit) = request.grit {
                        ui.label(format!("Separate Shaper Grit: {grit:.3}"));
                    }
                    if ui.button("Copy draft settings").clicked() {
                        ui.ctx().copy_text(request.body.to_string());
                    }
                    if ui.button("Discard retained draft").clicked() {
                        self.entry = None;
                        self.message.clear();
                        return Ok(());
                    }
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.monospace(format!("{:#}", request.body));
                    });
                }
                return Ok(());
            }
            self.entry = None;
            self.message =
                "The project changed. Choose a track to load its current settings.".into();
        }
        if self.entry.is_none() {
            let mut target = None;
            ui.heading("Choose an instrument track");
            ui.label("Select a verified Forge instrument or convert editable synth clips. Apply renders a new backing. Undo restores the previous track.");
            let selected = s.selection().track;
            if s.document().tracks().is_empty() {
                ui.label(
                    "Create a synth clip in MIDI Studio, then save the project to get started.",
                );
            }
            egui::ScrollArea::vertical()
                .max_height(350.)
                .show(ui, |ui| {
                    for (i, track) in s.document().tracks().iter().enumerate() {
                        let kind = if track.native_instrument().is_some() {
                            "Edit Forge"
                        } else if crate::media::freeze::forge::present(track) {
                            "Compatibility audio"
                        } else {
                            "Convert synth"
                        };
                        if ui
                            .selectable_label(
                                selected == Some(track.id()),
                                format!("{}  ·  {}  ·  {kind}", i + 1, track.name()),
                            )
                            .clicked()
                        {
                            target = Some(track.id());
                        }
                    }
                });
            if let Some(owner) = target {
                self.entry = Some(Entry::new(s, owner, presets)?);
                self.editor = Editor::default();
                self.message.clear();
            }
            return Ok(());
        }
        let Some(entry) = &mut self.entry else {
            return Ok(());
        };
        let target = entry.draft.target();
        let owner = s.document().track(target.track).ok_or("Missing track")?;
        ui.strong(owner.name());
        if entry.pending.is_some() {
            ui.label("Applying Forge edits… Closing only cancels if the edit is still pending when the close is handled. If already applied, use Undo.");
            ui.spinner();
            return Ok(());
        }
        if entry.convert {
            ui.label("Apply converts this track's synth clips to Forge. Undo restores them.");
        }
        let mappings = presets
            .iter()
            .find(|p| p.name == entry.draft.name())
            .map_or(&[][..], |p| p.mappings.as_slice());
        let waveform = self.scope.preview(ui.ctx(), &entry.draft);
        let inputs = Inputs {
            presets,
            waveform,
            mappings,
        };
        let available =
            !s.read_only() && !s.is_saving() && !s.waiting_on_plugins() && s.media.pending() == 0;
        if !available {
            ui.weak("Finish the current operation to apply a patch.");
        }
        // Observe edits, not repaints: a later touch in Flow wins even while
        // this window is still showing its previous automation destination.
        let touch = |d: &Draft| d.last_touched().map(|key| (key, d.value(key)));
        let previous = touch(&entry.draft);
        if let Ok(rate_context) = LfoRateContext::new(
            s.document().tempo().get(),
            if s.audio.status().playing {
                LfoTransportState::Playing
            } else {
                LfoTransportState::Stopped
            },
        ) {
            self.editor.set_lfo_rate_context(rate_context);
        }
        let action = ui
            .add_enabled_ui(available, |ui| {
                self.editor.show(ui, &mut entry.draft, inputs)
            })
            .inner;
        if !entry.convert
            && previous != touch(&entry.draft)
            && let Some(key) = entry.draft.last_touched()
        {
            s.touch_forge_control(target.track, target.slot, key);
        }
        match action {
            Some(Action::Apply(request)) => {
                if !entry.current(s) || request.target != target {
                    return Err("Forge target changed".into());
                }
                entry.pending = Some(s.commit_forge_patch(request, entry.convert)?);
                self.message.clear();
            }
            Some(Action::Cancel) => {
                self.entry = None;
                self.message.clear();
            }
            None => (),
        }
        Ok(())
    }
}
