use super::*;
use crate::{AppOptions, AppPaths, project};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use rizz_core::{
    BuiltinKind, Clip, ClipId, ConstantTempoMap, DeviceKind, DeviceSlot, MediaId, MediaRef,
    ParamValues, Passthrough, Rgb, Ticks,
};
use rizz_engine::{DspProcessorFactory, forge_score};
use rizz_persist::{NoCodec, open_project, save_atomic};
use rizz_ui::model::ModelAction;
use rizzdaw_cli::{Staging, forge::ProjectForge};
use serde_json::json;
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub(crate) fn settle(s: &mut Session) {
    let limit = Instant::now() + Duration::from_secs(60);
    while s.busy() {
        s.tick().unwrap();
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(3));
    }
}

// The source clip's pattern, not the rendered audio, supplies the score.
pub(crate) fn synth(root: &Path) -> (Session, TrackId) {
    let id = TrackId::new();
    // A missing reference opens the host Locate modal before browser delivery.
    let audio = root.join("midi.wav");
    let mut wav = hound::WavWriter::create(
        &audio,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..96000 {
        wav.write_sample(0_i16).unwrap();
    }
    wav.finalize().unwrap();
    let source = MediaRef::new(
        MediaId::new(),
        audio.to_str().unwrap(),
        rizz_media::to_hex(&rizz_media::hash_file(&audio).unwrap()),
        1,
        48000,
        96000,
    )
    .unwrap();
    let data = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
        "version":1,"tone":"Silk","bars":1,"step":240,"root":0,"scale":"Major",
        "notes":[{"start":0,"duration":960,"key":36,"velocity":100}]}}});
    let note = Clip::new(ClipId::new(), source.id(), Ticks::ZERO, Ticks(3840))
        .unwrap()
        .with_passthrough(Passthrough::from_json(data.to_string()));
    let shaper = |enabled| {
        Arc::new(
            DeviceSlot::new(DeviceId::new(), DeviceKind::Builtin(BuiltinKind::Shaper))
                .with_enabled(enabled)
                .with_params(ParamValues::new().with("drive_db", 6.).with("bias", 0.125)),
        )
    };
    let track = Track::new(id, "Bass", Rgb::new(110, 180, 90))
        .with_clip(note.into())
        .with_devices(vec![shaper(false), shaper(true)])
        .with_passthrough(Passthrough::from_json(r#"{"future.vendor":42}"#));
    let doc = (*project::untitled())
        .clone()
        .with_media(source.into())
        .with_tracks(vec![track.into()]);
    let path = root.join("song.rizz");
    save_atomic(
        &path,
        &doc,
        &Default::default(),
        &project::DspCodec,
        &Default::default(),
    )
    .unwrap();
    let mut s = Session::new(&AppOptions {
        null_audio: true,
        paths: Some(AppPaths::under(root)),
        ..Default::default()
    })
    .unwrap();
    s.open_confirmed(&path).unwrap();
    settle(&mut s);
    assert!(s.media.missing.is_empty());
    (s, id)
}

impl Panel {
    pub(crate) fn begin_test_conversion(&mut self, s: &Session, id: TrackId) {
        self.library = Some(library().unwrap());
        self.open = true;
        self.entry = Some(Entry::new(s, id, self.library.as_ref().unwrap()).unwrap());
    }

    pub(crate) fn defer_library(&mut self) -> std::sync::mpsc::Sender<()> {
        assert!(self.loading.is_none() && self.entry.is_none());
        let (tx, rx) = std::sync::mpsc::channel();
        self.library = None;
        self.loading = Some(std::thread::spawn(move || {
            rx.recv().map_err(|e| e.to_string())?;
            library()
        }));
        tx
    }

    pub(crate) fn browser_draft(&self) -> Option<(TrackId, &str)> {
        self.entry
            .as_ref()
            .map(|e| (e.draft.target().track, e.draft.name()))
    }
}

#[test]
fn forge_desktop_supplies_project_tempo_to_sync_to_free_conversion() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    s.apply(ModelAction::SetTempo(60.)).unwrap();
    let mut panel = Panel::default();
    panel.begin_test_conversion(&s, id);
    panel.editor.page = rizz_ui::views::forge::Page::Mod;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(
            |ui, (p, s): &mut (Panel, Session)| p.show(ui.ctx(), s),
            (panel, s),
        );
    h.run_steps(4);

    let preview = h.get_by_label("lfo1 synchronized-to-free conversion preview");
    assert!(!preview.accesskit_node().is_disabled());
    assert!(
        preview
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("1/8T") && value.contains("3.00 Hz")),
        "60 BPM must make 1/8T preview 3 Hz rather than the 120 BPM fallback"
    );
    let before = h.state().0.entry.as_ref().unwrap().draft.patch().clone();
    preview.click();
    h.run_steps(4);
    assert_eq!(h.state().0.entry.as_ref().unwrap().draft.patch(), &before);
    h.get_by_label("lfo1 synchronized-to-free conversion commit")
        .click();
    h.run_steps(4);
    let draft = &h.state().0.entry.as_ref().unwrap().draft;
    assert_eq!(draft.value("lfo1.sync"), Some(json!("free")));
    assert!((draft.plain("lfo1.rate").unwrap() - 3.).abs() < 1e-8);
}

#[test]
fn forge_desktop_library_round_trips_every_factory_sound_through_the_draft() {
    let all = library().unwrap();
    assert_eq!(all.len(), 128);
    assert_eq!(all.iter().filter(|p| p.mappings.len() == 4).count(), 48);
    let target = Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 1,
    };
    let mut d = Draft::new(target, json!({"version":1,"set":{}})).unwrap();
    for preset in &all {
        d.select(preset).unwrap();
        let req = d.request().unwrap();
        assert!(req.replace);
        assert_eq!(req.grit, None);
        assert_eq!(req.body["preset"], preset.name);
        let wire = rizzdaw_cli::forge_edit::patch(None, &req.body).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&wire).unwrap(),
            preset.patch,
            "{}",
            preset.name
        );
    }
}

#[test]
fn forge_browser_request_rechecks_delayed_owner_and_preserves_unsaved_draft() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    let original = s.document().clone();
    let mut panel = Panel::default();
    panel.choose_preset(&s, id, "Crosswalk");
    assert!(panel.open && panel.entry.is_none());
    // A change and undo can restore the original Arc during library loading.
    s.apply(ModelAction::SetTrackVolume(0, -4.)).unwrap();
    s.apply(ModelAction::Undo).unwrap();
    panel.library = Some(library().unwrap());
    assert!(Arc::ptr_eq(s.document(), &original));
    assert!(panel.load_requested(&s).is_err());
    assert!(panel.entry.is_none() && panel.requested.is_none());
    panel.choose_preset(&s, id, "Crosswalk");
    panel.load_requested(&s).unwrap();
    let entry = panel.entry.as_mut().unwrap();
    assert!(entry.convert);
    assert_eq!(entry.draft.target().track, id);
    assert_eq!(entry.draft.name(), "Crosswalk");
    entry.draft.set_plain("filter1.drive", 7.).unwrap();
    let pending = entry.draft.request().unwrap();
    panel.choose_preset(&s, id, "Floor Pillow");
    assert!(panel.message.contains("Apply or cancel"));
    assert!(panel.requested.is_none());
    assert_eq!(
        panel.entry.as_ref().unwrap().draft.request().unwrap().body,
        pending.body
    );
    assert!(Arc::ptr_eq(s.document(), &original));
    assert_eq!(s.undo_len(), 0);
}

#[test]
fn delayed_browser_draft_honors_escape_rack_conflict_and_explicit_library_retry() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (s, id) = synth(root.path());
    let original = s.document().clone();
    let mut panel = Panel::default();
    let release = panel.defer_library();
    panel.choose_preset(&s, id, "Crosswalk");
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280., 720.))
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(
            |ui, (p, s): &mut (Panel, Session)| p.show(ui.ctx(), s),
            (panel, s),
        );
    h.run_steps(3);
    assert!(h.state().0.requested.is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    release.send(()).unwrap();
    let (p, s) = h.state_mut();
    assert!(!p.open && p.requested.is_none() && p.take_loaded().is_none());
    p.library = Some(p.loading.take().unwrap().join().unwrap().unwrap());
    p.choose_preset(s, id, "Crosswalk");
    let rack = egui::Id::unique(("rack draft", s.studio_epoch(), id));
    h.ctx.data_mut(|d| d.insert_temp(rack, true));
    h.run_steps(3);
    h.ctx.data_mut(|d| d.insert_temp(rack, false));
    let (p, s) = h.state_mut();
    assert!(p.entry.is_none() && p.requested.is_none() && p.take_loaded().is_none());
    p.library = None;
    p.loading = Some(std::thread::spawn(|| Err("Fixture library failure".into())));
    p.choose_preset(s, id, "Crosswalk");
    let until = Instant::now() + Duration::from_secs(10);
    while !h.state().0.load_failed {
        assert!(Instant::now() < until);
        h.run_steps(2);
    }
    h.run_steps(4);
    let (p, s) = h.state_mut();
    assert!(p.loading.is_none() && p.requested.is_none() && p.take_loaded().is_none());
    assert!(p.message.contains("Fixture library failure"));
    assert!(Arc::ptr_eq(s.document(), &original));
    h.get_by_label("Retry loading Forge library").click();
    h.run_steps(3);
    let (p, s) = h.state_mut();
    assert!(!p.load_failed && (p.loading.is_some() || p.library.is_some()));
    assert!(p.entry.is_none() && p.requested.is_none() && p.take_loaded().is_none());
    assert_eq!(s.undo_len(), 0);
}

#[test]
fn forge_conflict_retains_patch_without_rebinding_or_overwriting_mixer_edits() {
    for pending in [false, true] {
        let root = Staging::new(&std::env::temp_dir()).unwrap();
        let (mut s, id) = synth(root.path());
        let original = s.document().clone();
        let mut panel = Panel::default();
        panel.begin_test_conversion(&s, id);
        let entry = panel.entry.as_mut().unwrap();
        entry.draft.set_plain("osc1.pos", 0.25).unwrap();
        let request = entry.draft.request().unwrap();
        if pending {
            entry.pending = Some(s.commit_forge_patch(request.clone(), true).unwrap());
        }
        s.apply(ModelAction::SetTrackVolume(0, -4.)).unwrap();
        let changed = s.document().clone();
        settle(&mut s);
        assert!(Arc::ptr_eq(&changed, s.document()));
        assert_eq!(s.undo_len(), 1);
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280., 720.))
            .with_context_setup(rizz_ui::theme::install)
            .build_ui_state(
                |ui, (p, s): &mut (Panel, Session)| p.show(ui.ctx(), s),
                (panel, s),
            );
        h.run_steps(4);
        assert!(h.query_by_label("Apply").is_none());
        let (p, s) = h.state_mut();
        assert!(p.open && p.guard_replacement(s).is_err());
        assert!(p.entry.as_ref().unwrap().pending.is_none());
        assert!(Arc::ptr_eq(&changed, s.document()));
        s.apply(ModelAction::Undo).unwrap();
        assert!(Arc::ptr_eq(&original, s.document()));
        p.choose_preset(s, id, "Crosswalk");
        assert!(p.requested.is_none());
        assert_eq!(p.entry.as_ref().unwrap().draft.request().unwrap(), request);
        h.run_steps(4);
        assert!(h.query_by_label("Apply").is_none());
        h.get_by_label("Copy draft settings").click();
        h.run_steps(2);
        assert!(h.state().0.entry.is_some());
        h.get_by_label("Discard retained draft").click();
        h.run_steps(3);
        let (p, s) = h.state();
        assert!(p.entry.is_none() && p.guard_replacement(s).is_ok());
        assert_eq!(s.undo_len(), 0);
        assert!(Arc::ptr_eq(&original, s.document()));
    }
}

#[test]
fn forge_failed_apply_keeps_edits_until_one_explicit_retry() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    let original = s.document().clone();
    let mut panel = Panel {
        library: Some(library().unwrap()),
        ..Default::default()
    };
    panel.choose_preset(&s, id, "Crosswalk");
    panel.load_requested(&s).unwrap();
    let draft = &mut panel.entry.as_mut().unwrap().draft;
    draft.set_plain("osc1.pos", 0.25).unwrap();
    draft.pattern("lfo1.pattern", None).unwrap();
    let expected = draft.request().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    s.media.fail_after_forge_decode = Some(tx);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280., 720.))
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(
            |ui, (panel, s): &mut (Panel, Session)| panel.show(ui.ctx(), s),
            (panel, s),
        );
    h.run_steps(5);
    h.get_by_label("Apply").click();
    h.run_steps(4);
    assert!(h.query_by_label("Apply").is_none());
    let (panel, s) = h.state_mut();
    let first = panel.entry.as_ref().unwrap().pending.clone().unwrap();
    assert!(first.get().is_none());
    settle(s);
    assert!(matches!(first.get(), Some(PatchOutcome::Failed(_))));
    let media = rx.try_recv().unwrap();
    assert!(s.audio.cache.native(media).is_none());
    assert!(s.audio.cache.get(media, s.audio.rate()).is_none());
    assert!(!root.path().join(format!("forge-{media}.wav")).exists());
    h.run_steps(6);
    let (panel, s) = h.state_mut();
    assert!(panel.open && panel.message.contains("Injected failure"));
    assert!(panel.guard_replacement(s).is_err());
    assert_eq!(s.media.pending(), 0);
    assert_eq!(s.undo_len(), 0);
    assert!(Arc::ptr_eq(s.document(), &original));
    panel.choose_preset(s, id, "Floor Pillow");
    assert!(panel.requested.is_none());
    let entry = panel.entry.as_ref().unwrap();
    assert!(entry.pending.is_none());
    assert_eq!(entry.draft.request().unwrap(), expected);
    h.get_by_label("Apply").click();
    h.run_steps(4);
    let (panel, s) = h.state_mut();
    let second = panel.entry.as_ref().unwrap().pending.clone().unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    settle(s);
    assert!(matches!(second.get(), Some(PatchOutcome::Published)));
    h.run_steps(4);
    let (panel, s) = h.state();
    assert!(!panel.open && panel.entry.is_none());
    assert_eq!(s.undo_len(), 1);
    let slot = s.document().track(id).unwrap().native_instrument().unwrap();
    assert_eq!(slot.id, expected.target.slot);
    let saved: Value = serde_json::from_str(&slot.patch_json).unwrap();
    assert_eq!(saved["preset"], "Crosswalk");
    assert_eq!(saved["set"]["osc1.pos"], 0.25);
    assert!(saved["set"].get("lfo1.pattern").is_none());
}

#[test]
fn forge_close_input_after_ready_print_reports_publication_and_allows_undo() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    let before = s.document().clone();
    let mut panel = Panel::default();
    panel.begin_test_conversion(&s, id);
    let entry = panel.entry.as_mut().unwrap();
    let ticket = s
        .commit_forge_patch(entry.draft.request().unwrap(), true)
        .unwrap();
    entry.pending = Some(ticket.clone());
    // Paint the pending window without polling, then deliver X in the first
    // normal frame after the worker is ready: begin_frame wins the race.
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280., 720.))
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(
            |ui, (p, s, poll): &mut (Panel, Session, bool)| {
                if *poll {
                    s.begin_frame().unwrap();
                }
                p.show(ui.ctx(), s);
                if *poll {
                    s.end_frame().unwrap();
                }
            },
            (panel, s, false),
        );
    h.run_steps(4);
    let limit = Instant::now() + Duration::from_secs(60);
    while !h.state().1.media.forge_ready() {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(3));
    }
    h.get_by_label("Close window").click();
    h.state_mut().2 = true;
    h.run_steps(3);
    let (p, s, _) = h.state_mut();
    assert!(matches!(ticket.get(), Some(PatchOutcome::Published)));
    assert!(!p.open && p.entry.is_none());
    assert!(
        s.notices
            .iter()
            .any(|n| n.contains("Forge edit applied") && n.contains("Undo"))
    );
    assert_eq!(s.undo_len(), 1);
    s.apply(ModelAction::Undo).unwrap();
    assert!(Arc::ptr_eq(s.document(), &before));
}

#[test]
fn forge_pending_close_and_same_path_reset_discard_only_the_submitted_entry() {
    for reset in [false, true] {
        let root = Staging::new(&std::env::temp_dir()).unwrap();
        let (mut s, id) = synth(root.path());
        let original = s.document().clone();
        let mut panel = Panel {
            library: Some(library().unwrap()),
            ..Default::default()
        };
        panel.choose_preset(&s, id, "Crosswalk");
        panel.load_requested(&s).unwrap();
        let entry = panel.entry.as_mut().unwrap();
        let ticket = s
            .commit_forge_patch(entry.draft.request().unwrap(), entry.convert)
            .unwrap();
        entry.pending = Some(ticket.clone());
        if reset {
            s.open_confirmed(&root.path().join("song.rizz")).unwrap();
            assert!(!Arc::ptr_eq(&original, s.document()));
            assert!(s.document().track(id).is_some());
            panel.resolve_apply(&s);
        } else {
            panel.close();
        }
        assert!(matches!(ticket.get(), Some(PatchOutcome::Cancelled)));
        assert!(!panel.open && panel.entry.is_none());
        // Reopen manually before the old worker is polled. Its result must not
        // publish or close the replacement draft, even on the very same Arc.
        panel.open = true;
        panel.entry = Some(Entry::new(&s, id, panel.library.as_ref().unwrap()).unwrap());
        let replacement = panel.entry.as_ref().unwrap().draft.request().unwrap();
        settle(&mut s);
        panel.resolve_apply(&s);
        assert!(panel.open);
        assert_eq!(panel.entry.unwrap().draft.request().unwrap(), replacement);
        assert!(
            s.document()
                .track(id)
                .unwrap()
                .native_instrument()
                .is_none()
        );
        assert_eq!(s.undo_len(), 0);
    }
}

#[test]
fn forge_desktop_cancel_and_convert_keep_the_original_until_a_verified_apply() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (s, id) = synth(root.path());
    let initial = s.document().clone();
    let panel = Panel {
        open: true,
        library: Some(library().unwrap()),
        ..Default::default()
    };
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280., 720.))
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(
            |ui, (panel, s): &mut (Panel, Session)| panel.show(ui.ctx(), s),
            (panel, s),
        );
    for button in ["Cancel", "Apply"] {
        h.run_steps(4);
        h.get_by_label("1  ·  Bass  ·  Convert synth").click();
        h.run_steps(5);
        let entry = h.state().0.entry.as_ref().unwrap();
        assert_eq!(entry.draft.name(), "Wobble 1/8T");
        h.get_by_label(button).click();
        h.run_steps(4);
        let (panel, s) = h.state_mut();
        assert!(Arc::ptr_eq(s.document(), &initial));
        assert_eq!(s.undo_len(), 0);
        assert_eq!(
            s.media.pending() > 0,
            button == "Apply",
            "{}",
            panel.message
        );
    }
    let (_, s) = h.state_mut();
    settle(s);
    assert_eq!(s.undo_len(), 1);
    let converted = s.document().clone();
    let owner = converted.track(id).unwrap();
    let slot = owner.native_instrument().unwrap();
    assert_eq!(owner.devices(), initial.track(id).unwrap().devices());
    assert_eq!(
        owner.passthrough(),
        initial.track(id).unwrap().passthrough()
    );
    let rate = converted.media()[&owner.clips()[0].media()].native_rate();
    let map = ConstantTempoMap::new(converted.tempo(), rate).unwrap();
    let score =
        forge_score::read(&converted, owner, slot.id, &map, &mut Default::default()).unwrap();
    let source = &initial.track(id).unwrap().clips()[0];
    assert_eq!(score.clips[0].id(), source.id());
    assert_eq!(score.clips[0].media(), source.media());
    s.apply(ModelAction::Undo).unwrap();
    assert!(Arc::ptr_eq(s.document(), &initial));
    s.apply(ModelAction::Redo).unwrap();
    assert!(Arc::ptr_eq(s.document(), &converted));
}

#[test]
fn forge_desktop_patch_and_grit_are_one_edit_with_stable_score_and_verified_reopen() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    let all = library().unwrap();
    let mut start = Entry::new(&s, id, &all).unwrap();
    start
        .draft
        .select(all.iter().find(|p| p.name == "Crosswalk").unwrap())
        .unwrap();
    let first = start.draft.request().unwrap();
    s.commit_forge_patch(first.clone(), true).unwrap();
    settle(&mut s);
    assert!(!start.current(&s));
    assert!(s.commit_forge_patch(first, true).is_err());
    let before = s.document().clone();
    let original = before.track(id).unwrap();
    let mut edit = Entry::new(&s, id, &all).unwrap();
    assert!(!edit.convert);
    assert_eq!(edit.draft.name(), "Crosswalk");
    assert!(edit.draft.patch()["set"]["lfo1.pattern"].is_object());
    edit.draft.pattern("lfo1.pattern", None).unwrap();
    edit.draft.set("lfo1.sync", json!("1/16")).unwrap();
    edit.draft.set_plain("filter1.drive", 9.).unwrap();
    edit.draft.set_plain("osc1.pos", 0.25).unwrap();
    let mut request = edit.draft.request().unwrap();
    assert_eq!(request.grit, None);
    assert_eq!(request.last_touched, Some("osc1.pos"));
    request.grit = Some(0.5);
    s.commit_forge_patch(request, false).unwrap();
    assert!(Arc::ptr_eq(s.document(), &before));
    settle(&mut s);
    assert_eq!(s.undo_len(), 2);
    let after = s.document().clone();
    let track = after.track(id).unwrap();
    let slot = track.native_instrument().unwrap();
    assert_eq!(slot.id, original.native_instrument().unwrap().id);
    assert_eq!(track.clips()[0].id(), original.clips()[0].id());
    assert_ne!(track.clips()[0].media(), original.clips()[0].media());
    assert_eq!(track.passthrough(), original.passthrough());
    assert_eq!(track.devices()[0], original.devices()[0]);
    assert_eq!(track.devices()[1].id(), original.devices()[1].id());
    assert_eq!(track.devices()[1].params().get("drive_db"), Some(18.));
    assert_eq!(track.devices()[1].params().get("bias"), Some(0.125));
    let patch: Value = serde_json::from_str(&slot.patch_json).unwrap();
    assert_eq!(patch["preset"], "Crosswalk");
    assert_eq!(patch["set"]["lfo1.sync"], "1/16");
    assert!(patch["set"].get("lfo1.pattern").is_none());
    assert_eq!(patch["set"]["osc1.pos"], 0.25);
    assert_eq!(patch["set"]["filter1.drive"], 0.25);
    let map = ConstantTempoMap::new(
        after.tempo(),
        after.media()[&track.clips()[0].media()].native_rate(),
    )
    .unwrap();
    let notes = |doc: &Document, owner: &Track| {
        forge_score::read(doc, owner, slot.id, &map, &mut Default::default())
            .unwrap()
            .clips
    };
    assert_eq!(notes(&before, original), notes(&after, track));
    s.apply(ModelAction::Undo).unwrap();
    assert!(Arc::ptr_eq(s.document(), &before));
    assert!(!edit.current(&s));
    s.apply(ModelAction::Redo).unwrap();
    assert!(Arc::ptr_eq(s.document(), &after));
    settle(&mut s);
    let saved = root.path().join("updated.rizz");
    s.save_as(&saved).unwrap();
    settle(&mut s);
    let dsp = DspProcessorFactory::new();
    let host = ProjectForge::new(&saved, &NoCodec, &dsp);
    let live = open_project(&saved, &host).unwrap().document;
    assert_eq!(live.track(id).unwrap().native_instrument(), Some(slot));
    s.open_confirmed(&saved).unwrap();
    settle(&mut s);
    assert!(
        s.document()
            .track(id)
            .unwrap()
            .native_instrument()
            .is_none()
    );
    assert!(matches!(Entry::new(&s,id,&all),Err(e) if e.contains("Compatibility playback")));
}

#[test]
fn forge_desktop_conversion_discards_stale_grit_and_clears_an_inherited_rate_pattern() {
    let root = Staging::new(&std::env::temp_dir()).unwrap();
    let (mut s, id) = synth(root.path());
    let initial = s.document().clone();
    let all = library().unwrap();
    let preset = all.iter().find(|p| p.name == "Crosswalk").unwrap();
    let edit = |s: &Session| {
        let mut entry = Entry::new(s, id, &all).unwrap();
        entry.draft.select(preset).unwrap();
        entry.draft.pattern("lfo1.pattern", None).unwrap();
        entry.draft.set("lfo1.sync", json!("1/16")).unwrap();
        entry.draft.set_plain("filter1.drive", 9.).unwrap();
        entry.draft.set_plain("osc1.pos", 0.25).unwrap();
        let mut request = entry.draft.request().unwrap();
        assert!(request.replace);
        assert_eq!(request.body["set"].get("lfo1.pattern"), Some(&Value::Null));
        request.grit = Some(0.5);
        request
    };
    let stale = edit(&s);
    let ticket = s.commit_forge_patch(stale.clone(), true).unwrap();
    let saved = root.path().join("busy.rizz");
    assert!(s.save_as(&saved).is_err());
    assert!(!saved.exists());
    s.apply(ModelAction::SetTrackVolume(0, -4.)).unwrap();
    s.apply(ModelAction::Undo).unwrap();
    settle(&mut s);
    assert!(matches!(ticket.get(), Some(PatchOutcome::Cancelled)));
    assert!(Arc::ptr_eq(s.document(), &initial));
    assert_eq!(s.undo_len(), 0);
    assert!(s.commit_forge_patch(stale, true).is_err());
    assert!(
        !std::fs::read_dir(root.path())
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("forge-"))
    );

    let request = edit(&s);
    s.commit_forge_patch(request, true).unwrap();
    settle(&mut s);
    assert_eq!(s.undo_len(), 1);
    let track = s.document().track(id).unwrap();
    let slot = track.native_instrument().unwrap();
    let patch: Value = serde_json::from_str(&slot.patch_json).unwrap();
    assert_eq!(patch["preset"], "Crosswalk");
    assert!(patch["set"].get("lfo1.pattern").is_none());
    assert_eq!(patch["set"]["lfo1.sync"], "1/16");
    let mut h = Harness::builder()
        .with_size(egui::vec2(860., 520.))
        .with_context_setup(rizz_ui::theme::install)
        .build_ui_state(|ui, s: &mut Session| s.lanes_ui(ui), s);
    h.get_by_label("Use last touched Forge control").click();
    h.run_steps(3);
    h.get_by_label("Create lane").click();
    h.run_steps(3);
    let s = h.state_mut();
    settle(s);
    let bank =
        rizz_engine::forge_node::lanes::Lanes::read(s.document().track(id).unwrap()).unwrap();
    assert_eq!(bank.lanes.len(), 1);
    assert_eq!(bank.lanes[0].target, "forge.osc1.pos");
    assert_eq!(bank.lanes[0].points[0].value, 0.25);
}
