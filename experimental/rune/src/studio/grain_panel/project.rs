//! Explicit project source requests. Keep one worker and only the latest
//! selection waiting behind it. Publish bins, never retain decoded PCM.
use super::{
    Capture, CloudModel, Origin, Studio,
    frames::{History, Span},
};
use crate::visuals::StereoPeaks;
use rizz_core::{ClipId, Document, MediaId, ProjectId, TrackId};
use std::{path::PathBuf, sync::Arc, thread::JoinHandle};

// The verified source reader itself has no instrument dependencies. Reuse
// that exact implementation in workspace-only builds as well.
#[cfg(not(feature = "manifold-experimental"))]
#[path = "../../controller/manifold/granular.rs"]
mod granular;
#[cfg(not(feature = "manifold-experimental"))]
use granular::GrainSource;
#[cfg(feature = "manifold-experimental")]
use rizzdaw_rune::controller::manifold::{
    grain_voice::print::recipe::Recipe, granular::GrainSource,
};

pub(super) const BUDGET: u64 = 256 * 1024 * 1024;
const COLUMNS: usize = 480;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone)]
pub(super) struct Selection {
    pub(super) session: ProjectId,
    revision: u64,
    track: TrackId,
    pub(super) clip: ClipId,
    #[cfg(feature = "manifold-experimental")]
    pub(super) recipe: Option<Arc<Recipe>>,
    pub(super) media: MediaId,
    pub(super) path: PathBuf,
}

impl Selection {
    fn read(s: &Studio) -> Option<Self> {
        let track = s.song.doc().tracks().get(s.track)?;
        let clip = track.clips().get(s.clip)?;
        Some(Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            track: track.id(),
            clip: clip.id(),
            #[cfg(feature = "manifold-experimental")]
            recipe: None,
            media: clip.media(),
            path: s.song.ctl.source().to_owned(),
        })
    }

    #[cfg(feature = "manifold-experimental")]
    pub(super) fn rebind(
        &mut self,
        revision: u64,
        track: TrackId,
        clip: ClipId,
        media: MediaId,
        path: PathBuf,
        recipe: Arc<Recipe>,
    ) {
        self.revision = revision;
        self.track = track;
        self.clip = clip;
        self.media = media;
        self.path = path;
        self.recipe = Some(recipe);
    }

    fn same_document(&self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.path == s.song.ctl.source()
    }

    // Only for returning to an edited preview. Workers, playback and print
    // must still own the actual selection via current().
    fn locate(&self, s: &Studio) -> Option<(usize, usize)> {
        self.same_document(s).then_some(())?;
        let tracks = s.song.doc().tracks();
        let ti = tracks.iter().position(|t| t.id() == self.track)?;
        let ci = tracks[ti]
            .clips()
            .iter()
            .position(|c| c.id() == self.clip && c.media() == self.media)?;
        Some((ti, ci))
    }

    pub(super) fn current(&self, s: &Studio) -> bool {
        self.same_document(s)
            && s.song.doc().tracks().get(s.track).is_some_and(|track| {
                track.id() == self.track
                    && track
                        .clips()
                        .get(s.clip)
                        .is_some_and(|clip| clip.id() == self.clip && clip.media() == self.media)
            })
    }
}

#[derive(Default)]
pub(super) struct Loader {
    requested: Option<Selection>,
    job: Option<(u64, JoinHandle<Result<Capture>>)>,
    message: Option<&'static str>,
}

impl Loader {
    pub(super) fn waiting(&self) -> bool {
        self.requested.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.requested = None;
        self.message = None;
    }

    pub(super) fn status(&self) -> Option<&'static str> {
        if self.waiting() {
            Some("Verifying selected clip…")
        } else {
            self.message
        }
    }
}

pub(crate) fn request(s: &mut Studio) {
    super::interrupt(s);
    s.grain_panel.capture = None;
    s.grain_panel.loader.requested = Selection::read(s);
}

// Keep the selected take as the revision guard, even when the original
// arrangement clip has gone. Its verified media window is the edit surface.
#[cfg(feature = "manifold-experimental")]
pub(super) fn recall(s: &mut Studio) {
    if s.grain_panel.loader.waiting()
        || s.grain_panel.instrument.busy()
        || s.song.ctl.browser_import_active()
    {
        return;
    }
    let Some(clip) = s.selected() else { return };
    let Ok(recipe) = Recipe::recall(s.song.doc(), clip) else {
        s.grain_panel.loader.message =
            Some("Unavailable recipe or source. Load selected to use the WAV.");
        return;
    };
    if !super::instrument::valid_performance(&recipe) {
        s.grain_panel.loader.message = Some("Invalid saved phrase. Load selected to use the WAV.");
        return;
    }
    request(s);
    if let Some(selection) = &mut s.grain_panel.loader.requested {
        selection.recipe = Some(Arc::new(recipe));
    }
}

pub(super) fn generated(clip: &rizz_core::Clip) -> bool {
    rizz_engine::freeze::has_pattern(clip)
        || clip.passthrough().as_json().is_some_and(|raw| {
            serde_json::from_str::<serde_json::Value>(raw)
                .is_ok_and(|fields| fields.get("org.rizzdaw.rack").is_some())
        })
}

// Metadata and resident bounds only. Share the worker admission checks with
// the chooser, without starting verification or treating peaks as proof.
fn source(s: &Studio, clip: ClipId, media: MediaId) -> Result<GrainSource> {
    let media = s
        .song
        .doc()
        .media()
        .get(&media)
        .ok_or("Clip media is missing. Choose another recording or import audio.")?;
    if s.song.ctl.native_audio(media.id()).is_none() {
        return Err("Audio offline. Relink the source or import audio.");
    }
    let (_, range) = s
        .song
        .ctl
        .sampler_region(clip)
        .map_err(|_| "Choose unlocked audio at 8–192 kHz trimmed to 16–1,440,000 frames.")?;
    GrainSource::new(media, range.start as u64..range.end as u64)
        .map_err(|_| "Use mono or stereo audio up to 12M frames, trimmed to 16–1,440,000 frames.")
}

pub(super) fn unavailable(s: &Studio, clip: &rizz_core::Clip) -> Option<&'static str> {
    if generated(clip) {
        return Some(
            "MIDI patterns and drum racks need audio. Print or record first, or import audio.",
        );
    }
    source(s, clip.id(), clip.media()).err()
}

fn spawn(s: &Studio, selection: Selection, revision: u64) -> Result<JoinHandle<Result<Capture>>> {
    #[cfg(feature = "manifold-experimental")]
    let source = match &selection.recipe {
        Some(r) => r
            .window(s.song.doc())
            .map_err(|_| "Relink original grain source.")?,
        None => source(s, selection.clip, selection.media)?,
    };
    #[cfg(not(feature = "manifold-experimental"))]
    let source = source(s, selection.clip, selection.media)?;
    let doc = s.song.doc().clone();
    std::thread::Builder::new()
        .name("grain-clip".into())
        .spawn(move || decode(doc, selection, source, revision))
        .map_err(|_| "Could not start the clip worker.")
}

fn decode(
    doc: Arc<Document>,
    selection: Selection,
    source: GrainSource,
    revision: u64,
) -> Result<Capture> {
    let clip = doc
        .track(selection.track)
        .and_then(|t| t.clip(selection.clip))
        .filter(|clip| clip.media() == selection.media)
        .ok_or("Clip source changed.")?;
    if generated(clip) {
        return Err("Select an audio clip rather than a MIDI pattern or drum rack.");
    }
    let pcm = source.read_stereo(&doc, &selection.path, BUDGET).map_err(
        |_| "Could not verify clip audio within the preview budget. Check the source media.",
    )?;
    let index = StereoPeaks::build(pcm).ok_or("Invalid clip audio.")?;
    let region = source.region();
    let frames = index.frames();
    if frames as u64 != region.end - region.start {
        return Err("Clip source length changed.");
    }
    let peaks = index
        .columns(0..frames, COLUMNS)
        .map(|p| p.combined())
        .collect();
    let original = CloudModel {
        key: format!("clip-{}-{revision}", selection.clip),
        peaks,
        crop_start: 0.,
        crop_end: 1.,
        position: 0.5,
        spray: 0.,
        voices: Vec::new(),
        frame_count: frames as u64,
        data_revision: revision,
    };
    Ok(Capture {
        hints: None,
        preview: original.clone(),
        original,
        sample_rate: source.rate(),
        origin: Origin::Clip {
            selection,
            name: clip.name().chars().take(48).collect(),
            #[cfg(feature = "manifold-experimental")]
            texture: super::texture::Texture::default(),
            crop: History::new(Span {
                start: region.start,
                end: region.end,
            }),
        },
    })
}

pub(super) fn paused_source(s: &Studio) -> Option<(usize, usize)> {
    let panel = &s.grain_panel;
    let capture = panel.capture.as_ref()?;
    let Origin::Clip { selection, .. } = &capture.origin else {
        return None;
    };
    if selection.current(s) || panel.loader.waiting() || !super::sources::edited(s) {
        return None;
    }
    selection.locate(s)
}

pub(super) fn poll(s: &mut Studio) -> bool {
    super::sources::clamp(s);
    if paused_source(s).is_some() {
        if s.grain_panel.paused {
            return false;
        }
        super::interrupt(s);
        s.grain_panel.paused = true;
        return true;
    }
    let resumed = std::mem::take(&mut s.grain_panel.paused);
    let state = &s.grain_panel;
    if state.capture.as_ref().is_some_and(|c| !c.current(s))
        || state
            .loader
            .requested
            .as_ref()
            .is_some_and(|sel| !sel.current(s))
    {
        super::interrupt(s);
        s.grain_panel.capture = None;
        s.grain_panel.loader.message =
            Some("Project or selection changed. Load a clip to start again.");
        return true;
    }
    let Some(selection) = &state.loader.requested else {
        return resumed;
    };
    // A superseded print or monitor preparation still owns the decode budget.
    #[cfg(feature = "manifold-experimental")]
    if state.instrument.busy() {
        return false;
    }
    let revision = state.revision;
    if let Some((_, job)) = &state.loader.job {
        if !job.is_finished() {
            return false;
        }
        let Some((token, job)) = s.grain_panel.loader.job.take() else {
            return false;
        };
        if token != revision {
            return false;
        }
        s.grain_panel.loader.requested = None;
        match job.join().unwrap_or(Err("Clip worker stopped.")) {
            Ok(c) if c.current(s) => {
                s.grain_panel.capture = Some(c);
                #[cfg(feature = "manifold-experimental")]
                super::instrument::apply_recall(s);
            }
            Ok(_) => s.grain_panel.loader.message = Some("Clip source changed."),
            Err(msg) => s.grain_panel.loader.message = Some(msg),
        }
        return true;
    }
    match spawn(s, selection.clone(), revision) {
        Ok(job) => {
            s.grain_panel.loader.job = Some((revision, job));
            false
        }
        Err(msg) => {
            s.grain_panel.loader.requested = None;
            s.grain_panel.loader.message = Some(msg);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_ui::cloud::{self, CloudHost, CloudIntent};
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    fn fixture() -> anyhow::Result<Studio> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.select_clip(0, 0);
        super::super::load(&mut s);
        Ok(s)
    }

    fn settle(s: &mut Studio) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while s.grain_panel.loader.waiting() {
            poll(s);
            assert!(Instant::now() < deadline, "clip worker timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn grains_empty_opens_existing_import_then_verifies_the_imported_selection()
    -> anyhow::Result<()> {
        use rune::{Env, Runtime};
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Empty.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(s, crate::view, (1600., 920.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(crate::commands::open_grains);
        rt.frame(0.016);
        assert!(rt.find("grain-selected-clip").is_some());
        let disabled = |rt: &Runtime<Studio>| {
            rt.elements().iter().any(|e| {
                !e.exiting && e.key.as_deref() == Some("grain-selected-clip") && e.disabled
            })
        };
        assert!(disabled(&rt));
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("grain-source-status")
                && e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Arrange") && t.contains("import audio"))
        }));
        assert!(rt.find("wui-cloud-f19-surface").is_none());
        assert!(rt.find("grain-prepare").is_none());
        rt.click("grain-import");
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("import-path"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        rt.paste(audio.to_str().unwrap());
        rt.frame(0.016);
        rt.click("confirm-import");
        let deadline = Instant::now() + Duration::from_secs(15);
        while rt.state.song.ctl.browser_import_active() {
            rt.update(|s, tx| {
                crate::browser::poll(s, tx);
            });
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.016);
        assert!(rt.state.page == crate::Page::Arrange, "{}", rt.state.notice);
        let imported = rt.state.song.doc().clone();
        assert_eq!(imported.tracks().len(), before.tracks().len());
        assert!(rt.state.grain_panel.capture.is_none());
        assert!(!disabled(&rt));
        rt.click("grain-selected-clip");
        rt.update(|s, tx| {
            settle(s);
            tx.instant();
        });
        rt.frame(0.016);
        let capture = rt.state.grain_panel.capture.as_ref().unwrap();
        assert!(capture.current(&rt.state));
        assert!(matches!(capture.origin, Origin::Clip { .. }));
        assert!(capture.preview.peaks.iter().any(|(lo, hi)| lo < hi));
        assert!(
            rt.find(&format!("wui-cloud-{}-surface", capture.preview.key))
                .is_some()
        );
        assert_eq!(
            rt.find("grain-prepare").is_some(),
            cfg!(feature = "manifold-experimental")
        );
        assert!(Arc::ptr_eq(&imported, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn grains_project_choice_uses_arrange_selection_and_reference_stays_silent()
    -> anyhow::Result<()> {
        use rune::{Cx, Env, Runtime};
        let mut rt = Runtime::new(
            fixture()?,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
            (760., 320.),
            Env::new(true, 1.),
        );
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click("grain-project-0-1");
        assert_eq!((rt.state.track, rt.state.clip), (0, 1));
        rt.update(|s, tx| {
            settle(s);
            tx.instant();
        });
        rt.frame(0.016);
        let c = rt.state.grain_panel.capture.as_ref().unwrap();
        assert!(c.current(&rt.state) && c.preview.voices.is_empty());
        rt.click("grain-reference");
        rt.frame(0.016);
        assert!(rt.find("wui-cloud-f19-surface").is_some());
        assert!(rt.find("grain-prepare").is_none() && rt.find("grain-print").is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn verified_clip_matches_native_pcm_and_never_inherits_reference_grains() -> anyhow::Result<()>
    {
        let mut s = fixture()?;
        let before = s.song.doc().clone();
        let history = s.song.ctl.undo_stack().undo_len();
        let clip = &before.tracks()[0].clips()[0];
        let (native, range) = s.song.ctl.sampler_region(clip.id())?;
        request(&mut s);
        assert!(s.cloud_model("f19").is_none());
        settle(&mut s);
        let m = &s.grain_panel.capture.as_ref().unwrap().preview;
        assert!(m.voices.is_empty());
        assert_eq!(m.frame_count, range.len() as u64);
        assert_eq!(m.peaks.len(), 480);
        let actual = native
            .channels()
            .iter()
            .flat_map(|ch| ch[range.clone()].iter())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
                (lo.min(v), hi.max(v))
            });
        let shown = m
            .peaks
            .iter()
            .copied()
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
            .unwrap();
        assert_eq!(shown, actual);
        let key = m.key.clone();
        let frames = m.frame_count as f32;
        s.emit_cloud(CloudIntent::SetCrop {
            cloud: key.clone(),
            start: 127. / frames,
            end: 137. / frames,
            gesture_id: 1,
        });
        assert_eq!(
            cloud::crop_frames(s.cloud_model(&key).unwrap()),
            Some((127., 10.))
        );
        s.emit_cloud(CloudIntent::SetCrop {
            cloud: key.clone(),
            start: 127. / frames,
            end: 128. / frames,
            gesture_id: 2,
        });
        assert_eq!(
            cloud::crop_frames(s.cloud_model(&key).unwrap()),
            Some((127., 10.))
        );
        super::super::reset(&mut s);
        assert!(s.cloud_model(&key).unwrap().voices.is_empty());
        s.select_clip(0, 1);
        assert!(
            s.cloud_model(&key).is_none(),
            "selection is guarded even before the next poll"
        );
        assert!(poll(&mut s));
        super::super::reference(&mut s);
        assert_eq!(s.cloud_model("f19").unwrap().voices.len(), 9);
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(history, s.song.ctl.undo_stack().undo_len());
        Ok(())
    }

    #[test]
    fn verified_wave_drag_previews_commits_and_cancels_without_editing_the_song()
    -> anyhow::Result<()> {
        use rune::{Cx, Env, Key, KeyEvent, Runtime};
        let mut s = fixture()?;
        request(&mut s);
        settle(&mut s);
        let doc = s.song.doc().clone();
        let original = s.grain_panel.capture.as_ref().unwrap().preview.clone();
        let id = format!("wui-cloud-{}-surface", original.key);
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 1024., 368.),
            (1024., 368.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let [x, y, w, h] = rt.presented(&id).unwrap().0;
        assert!(w > 640. && h > 110.);
        let model = |rt: &Runtime<Studio>| rt.state.cloud_model(&original.key).unwrap().clone();
        let mid = y + h * 0.5;
        for (from, to) in [(x + 2., 0.25), (x + w - 2., 0.75), (x + w * 0.5, 0.375)] {
            let before = model(&rt);
            rt.pointer_down(from, mid);
            rt.pointer_move(x + to * w, mid);
            rt.frame(0.016);
            assert_eq!(model(&rt), before);
            rt.pointer_up(x + to * w, mid);
            rt.frame(0.016);
            assert_eq!(model(&rt).data_revision, before.data_revision + 1);
        }
        let cropped = model(&rt);
        assert!((cropped.crop_start - 0.25).abs() < 0.001);
        assert!((cropped.crop_end - 0.75).abs() < 0.001);
        assert!((cropped.position - 0.25).abs() < 0.001);
        let [sx, sy, sw, sh] = rt.presented("grain-spray-slider").unwrap().0;
        let (px, py) = (sx + sw * 0.5, sy + sh * 0.5);
        rt.pointer_down(px, py);
        rt.frame(0.016);
        assert_eq!(model(&rt), cropped);
        let [_, _, width, _] = rt.presented("grain-spray-range").unwrap().0;
        assert!((width - 0.1 * w).abs() < 1.);
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.pointer_up(px, py);
        rt.frame(0.016);
        assert_eq!(model(&rt), cropped);
        assert!(rt.state.cloud_ui().drag.is_none());
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(0.016);
        assert!((model(&rt).spray - 0.5).abs() < 0.001);
        rt.click("grain-advanced");
        rt.frame(0.016);
        assert!(rt.state.grain_panel.advanced);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn project_crop_entry_previews_then_commits_without_another_read() -> anyhow::Result<()> {
        use rune::{Cx, Env, Key, KeyEvent, Runtime};
        let mut s = fixture()?;
        request(&mut s);
        settle(&mut s);
        let doc = s.song.doc().clone();
        let history = s.song.ctl.undo_stack().undo_len();
        let capture = s.grain_panel.capture.as_ref().unwrap();
        let Origin::Clip { crop, .. } = &capture.origin else {
            panic!("expected verified clip")
        };
        let first = crop.bounds.start;
        let frames = crop.bounds.frames();
        let key = capture.preview.key.clone();
        let bins = capture.preview.peaks.as_ptr();
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
            (760., 320.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("grain-value-end");
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-end"));
        rt.paste(&(first + 7).to_string());
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|v| v.starts_with("7 fr ·")))
        );
        let c = rt.state.grain_panel.capture.as_ref().unwrap();
        assert_eq!(cloud::crop_frames(&c.preview), Some((0., frames as f64)));
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(0.016);
        let m = rt.state.cloud_model(&key).unwrap();
        assert_eq!(cloud::crop_frames(m), Some((0., 7.)));
        assert_eq!(m.peaks.as_ptr(), bins);
        assert!(m.voices.is_empty());
        rt.click("grain-start-more");
        rt.frame(0.016);
        assert_eq!(
            cloud::crop_frames(rt.state.cloud_model(&key).unwrap()),
            Some((1., 6.))
        );
        rt.click("grain-undo");
        rt.frame(0.016);
        assert_eq!(
            cloud::crop_frames(rt.state.cloud_model(&key).unwrap()),
            Some((0., 7.))
        );
        rt.click("grain-value-start");
        rt.frame(0.016);
        rt.frame(0.016);
        rt.paste(&(first + 3).to_string());
        rt.state.select_clip(0, 1);
        rt.key(KeyEvent::from(Key::Enter));
        assert_eq!(
            cloud::crop_frames(&rt.state.grain_panel.capture.as_ref().unwrap().preview),
            Some((0., 7.))
        );
        assert!(poll(&mut rt.state));
        assert!(rt.state.grain_panel.entry.is_none());
        assert!(rt.state.grain_panel.loader.job.is_none());
        assert!(!rt.state.grain_panel.loader.waiting());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn hidden_and_superseded_requests_cannot_publish() -> anyhow::Result<()> {
        let mut s = fixture()?;
        request(&mut s);
        super::super::interrupt(&mut s);
        assert!(!poll(&mut s));
        assert!(s.grain_panel.loader.job.is_none());
        request(&mut s);
        poll(&mut s);
        let first = s.grain_panel.loader.job.as_ref().unwrap().0;
        s.select_clip(0, 1);
        request(&mut s);
        assert_eq!(s.grain_panel.loader.job.as_ref().unwrap().0, first);
        settle(&mut s);
        let c = s.grain_panel.capture.as_ref().unwrap();
        assert!(c.current(&s));
        assert_ne!(c.preview.data_revision, first);
        assert!(c.preview.voices.is_empty());
        Ok(())
    }
}
