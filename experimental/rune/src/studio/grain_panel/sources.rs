//! Arrange owns selection. Even a resident waveform is only a candidate:
//! every choice goes through the same explicit, verified clip request.
use super::{
    Capture, Origin, Studio, Tokens, button, button_tx, load, project, reference, request_clip,
};
use crate::design::{CAPTION, LABEL, SECTION};
use rune::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};

const PAGE_SIZE: usize = 3;

#[derive(Default)]
pub(super) struct State {
    session: Option<rizz_core::ProjectId>,
    page: usize,
}

impl State {
    fn page_for(&self, session: rizz_core::ProjectId) -> usize {
        if self.session == Some(session) {
            self.page
        } else {
            0
        }
    }

    fn set_page(&mut self, session: rizz_core::ProjectId, page: usize) {
        self.session = Some(session);
        self.page = page;
    }
}

fn candidates<'a>(
    s: &'a Studio,
    selected_id: Option<rizz_core::ClipId>,
) -> impl Iterator<Item = (usize, usize, &'a rizz_core::Track, &'a rizz_core::Clip)> {
    s.song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .flat_map(|(ti, track)| {
            track
                .clips()
                .iter()
                .enumerate()
                .map(move |(ci, c)| (ti, ci, track.as_ref(), c.as_ref()))
        })
        .filter(move |(_, _, _, clip)| {
            Some(clip.id()) != selected_id
                && s.song.peaks.contains_key(&clip.media())
                && project::unavailable(s, clip).is_none()
        })
}

pub(super) fn clamp(s: &mut Studio) {
    let session = s.session_id;
    let cur = s.grain_panel.sources.page_for(session);
    if cur == 0 {
        return;
    }
    let selected_id = s.selected().map(|c| c.id());
    let total = candidates(s, selected_id).count();
    let last = total.div_ceil(PAGE_SIZE).saturating_sub(1);
    if cur > last {
        s.grain_panel.sources.set_page(session, last);
    }
}

// A live Strings part needs a clear lane to print. Preserve opaque instrument
// slots too, including when this build cannot open their editor.
fn instrument_lane(track: &rizz_core::Track) -> bool {
    type Fields = std::collections::BTreeMap<String, serde::de::IgnoredAny>;
    track.native_instrument().is_some()
        || track.passthrough().as_json().is_some_and(|raw| {
            // Inspect only top-level keys, never decode an instrument patch.
            let Ok(fields) = serde_json::from_str::<Fields>(raw) else {
                return true;
            };
            fields.contains_key(rizzdaw_rune::controller::forge::FORGE_KEY)
                || fields.contains_key("org.rizzdaw.experimental.manifold")
        })
}

fn import_blocked(s: &Studio) -> bool {
    #[cfg(feature = "manifold-experimental")]
    if crate::native_part::discovery::busy(s) {
        return true;
    }
    s.prompt.is_some()
        || s.record.active()
        || s.midiin.active()
        || s.automation.active()
        || crate::forge::pending(s)
        || s.song.ctl.undo_stack().in_gesture()
        || s.song.ctl.browser_import_active()
        || s.grain_panel.loader.waiting()
}

fn import_new_track(s: &mut Studio, tx: &mut Tx) {
    if import_blocked(s) {
        s.notice = "Finish the current edit, take or import first".into();
        return;
    }
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let track = s.track;
    let tick = s.position;
    crate::link::before_chooser(s);
    let options = FileDialogOptions {
        title: "Import audio onto a new track at the playhead".into(),
        ..Default::default()
    }
    .filter("WAV, FLAC or MP3", &["wav", "flac", "mp3"]);
    tx.open_file(options, move |s: &mut Studio, answer, tx| {
        if session != s.session_id || !crate::workspace::mounted(s, crate::workspace::Panel::Grains)
        {
            return;
        }
        if revision != s.song.ctl.document_revision() || track != s.track || import_blocked(s) {
            s.notice = "Import cancelled · finish edits and choose audio again".into();
            return;
        }
        match answer {
            // This is Browser's explicit “Import onto new track” transaction.
            // No lane is created until verification and decode succeed.
            Ok(Some(path)) => crate::browser::start_file_import(
                s,
                &path,
                None,
                tick,
                crate::browser::ImportDestination::Arrange,
            ),
            Ok(None) => s.notice = "File selection cancelled".into(),
            Err(_) => {
                s.notice =
                    "Chooser unavailable · select or add an audio track and use Import audio".into()
            }
        }
        tx.instant();
    });
}

fn example(t: Tokens) -> El {
    button(
        t,
        "grain-reference",
        "Silent demo",
        "Show the silent F19 waveform example",
        124.,
        reference,
    )
    .help("Static snapshot only. Replaces the current crop and texture without playing audio.")
    .press_on_return()
}

fn blocked(s: &Studio) -> Option<&'static str> {
    if s.grain_panel.loader.waiting() {
        Some("Verifying selected clip…")
    } else if s.song.ctl.browser_import_active() {
        Some("Importing audio… Wait for the new clip, then load it.")
    } else if let Some(clip) = s.selected() {
        project::unavailable(s, clip)
    } else {
        Some("Selected clip: none. Pick an audio clip in Arrange or import audio here.")
    }
}

fn selected(s: &Studio, t: Tokens, reason: Option<&'static str>) -> El {
    let id = s.selected().map(|c| c.id());
    let help = reason.unwrap_or("Verify and load the selected audio clip before gain or effects");
    button(
        t,
        "grain-selected-clip",
        if s.grain_panel.loader.waiting() {
            "Verifying…"
        } else {
            "Load selected"
        },
        help,
        124.,
        move |s| {
            if id.is_some() && id == s.selected().map(|c| c.id()) && blocked(s).is_none() {
                request_clip(s);
            }
        },
    )
    .help(help)
    .press_on_return()
    .disabled(reason.is_some())
}

pub(super) fn bar(s: &Studio, t: Tokens, c: &Capture) -> El {
    row()
        .gap(6.)
        .child(
            button(
                t,
                "grain-sources",
                "Sources…",
                "Close this preview and choose another source",
                124.,
                load,
            )
            .help("Discard this crop and texture to choose project audio or import a file.")
            .press_on_return(),
        )
        .child(match c.origin {
            Origin::Reference { .. } => selected(s, t, blocked(s)),
            Origin::Clip { .. } => example(t),
        })
}

pub(super) fn chooser(s: &Studio, t: Tokens, w: f32, h: f32) -> El {
    // Compose may host the 760pt canvas in a 560pt scrolling split.
    let width = (w - 24.).clamp(256., 524.);
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let selected_id = s.selected().map(|c| c.id());
    let reason = blocked(s);
    let target = s.song.doc().tracks().get(s.track);
    let lane = s.track;
    let new_track = target.is_none_or(|track| instrument_lane(track));
    let selection = match s.selected() {
        Some(clip) => format!(
            "Selected clip · {} · T{} · {} · #{} · {}",
            if project::generated(clip) {
                "Pattern"
            } else {
                "Audio"
            },
            s.track + 1,
            s.song.doc().tracks()[s.track].name(),
            s.clip + 1,
            clip.name()
        ),
        None => "Start with a recording or an imported audio clip".into(),
    };
    let note = |v: &str| {
        text(v.to_owned())
            .font(CAPTION)
            .color(t.secondary)
            .w(width)
            .wrap()
    };
    let guidance = if new_track {
        "WAV, FLAC or MP3 → new track at playhead. After import, choose Load selected."
    } else {
        "WAV, FLAC or MP3 → selected track at playhead. After import, choose Load selected."
    };
    let import = button_tx(
        t,
        "grain-import",
        if new_track {
            "Import → new…"
        } else {
            "Import audio…"
        },
        if new_track {
            "Import audio at the playhead on a new track"
        } else {
            "Import audio at the playhead on the selected track"
        },
        124.,
        move |s, tx| {
            if s.session_id != session
                || s.song.ctl.document_revision() != revision
                || s.track != lane
            {
                return;
            }
            if new_track {
                import_new_track(s, tx);
            } else if s
                .song
                .doc()
                .tracks()
                .get(lane)
                .is_some_and(|track| !instrument_lane(track))
            {
                crate::browser::import::open(s, tx);
            }
        },
    )
    .press_on_return()
    .help(guidance)
    .disabled(s.grain_panel.loader.waiting() || s.song.ctl.browser_import_active());
    let import = if reason.is_some() {
        import.fill(t.accent.alpha(0.24))
    } else {
        import
    };
    #[cfg(feature = "manifold-experimental")]
    let route =
        "Load audio → Prepare keys to audition · Phrase or Example → Print WAV to a new track";
    #[cfg(not(feature = "manifold-experimental"))]
    let route =
        "Waveform preview only in this build. Load audio to explore the crop and grain position.";
    // Keep held clicks from transferring to a replacement project or selection.
    let mut body = col()
        .gap(6.)
        .w(width)
        .key(format!(
            "grain-choices-{session}-{revision}-{}-{selected_id:?}",
            s.track
        ))
        .child(text("Grains · Choose audio").font(SECTION).color(t.text))
        .child(note(route).key("grain-route"))
        .child(
            text(selection.clone())
                .font(LABEL)
                .key("grain-selection")
                .color(t.text)
                .w(width)
                .truncate()
                .help(selection),
        )
        .child(row().gap(6.).child(selected(s, t, reason)).child(import))
        .child(
            note(reason.or(s.grain_panel.loader.status()).unwrap_or(
                "Load selected to verify the clip’s original audio before gain and effects.",
            ))
            .color(t.accent)
            .key("grain-source-status"),
        )
        .child(note(guidance));
    #[cfg(feature = "manifold-experimental")]
    if s.selected().is_some_and(|clip| {
        rizzdaw_rune::controller::manifold::grain_voice::print::recipe::Recipe::recall(
            s.song.doc(),
            clip,
        )
        .is_ok()
    }) {
        body = body.child(button(t, "grain-recall", "Recall recipe", "Verify the original grain source and restore the print settings", 124., move |s| {
            if s.session_id == session && s.song.ctl.document_revision() == revision && s.selected().map(|c| c.id()) == selected_id {
                project::recall(s);
            }
        }).press_on_return().disabled(s.grain_panel.loader.waiting() || s.grain_panel.instrument.busy() || s.song.ctl.browser_import_active())
            .help("Restore the original crop, sound and phrase or MIDI snapshot. Print creates another take at the playhead. Load selected uses the WAV instead."));
    }
    // Every verified project audio clip is reachable via bounded paging;
    // offline and generated clips are excluded and refused at click time too.
    let all_candidates: Vec<_> = candidates(s, selected_id).collect();
    let total = all_candidates.len();
    let pages = total.div_ceil(PAGE_SIZE).max(1);
    let page = s.grain_panel.sources.page_for(session).min(pages - 1);
    let start = page * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(total);
    if total > PAGE_SIZE {
        let prev = button(
            t,
            "grain-sources-prev",
            "Prev",
            "Previous page of project audio clips",
            64.,
            move |s| {
                if s.session_id == session && s.song.ctl.document_revision() == revision {
                    let cur = s.grain_panel.sources.page_for(session).min(pages - 1);
                    s.grain_panel
                        .sources
                        .set_page(session, cur.saturating_sub(1));
                }
            },
        )
        .press_on_return()
        .disabled(page == 0);
        let next = button(
            t,
            "grain-sources-next",
            "Next",
            "Next page of project audio clips",
            64.,
            move |s| {
                if s.session_id == session && s.song.ctl.document_revision() == revision {
                    let cur = s.grain_panel.sources.page_for(session).min(pages - 1);
                    s.grain_panel
                        .sources
                        .set_page(session, (cur + 1).min(pages - 1));
                }
            },
        )
        .press_on_return()
        .disabled(page + 1 >= pages);
        let summary = format!(
            "Clips {}–{} of {total} · page {}/{pages}",
            start + 1,
            end,
            page + 1
        );
        body = body.child(
            row().gap(6.).center_y().child(prev).child(next).child(
                text(summary)
                    .key("grain-sources-page")
                    .font(CAPTION)
                    .color(t.secondary),
            ),
        );
    }
    for &(ti, ci, track, clip) in &all_candidates[start..end] {
        let id = clip.id();
        let face = format!(
            "Load project audio · T{} · {} · clip {} · {}",
            ti + 1,
            track.name(),
            ci + 1,
            clip.name()
        );
        let pick = button(
            t,
            &format!("grain-project-{ti}-{ci}"),
            &face,
            &face,
            width,
            move |s| {
                if session == s.session_id
                    && revision == s.song.ctl.document_revision()
                    && s.song
                        .doc()
                        .tracks()
                        .get(ti)
                        .and_then(|tr| tr.clips().get(ci))
                        .is_some_and(|c| {
                            c.id() == id
                                && s.song.peaks.contains_key(&c.media())
                                && project::unavailable(s, c).is_none()
                        })
                {
                    s.select_clip(ti, ci);
                    s.reveal_track();
                    request_clip(s);
                }
            },
        )
        .press_on_return()
        .disabled(s.grain_panel.loader.waiting() || s.song.ctl.browser_import_active())
        .help(format!("Select in Arrange and verify · {face}"));
        body = body.child(pick);
    }
    let demo = if width >= 480. {
        row()
            .gap(8.)
            .center_y()
            .child(example(t))
            .child(note("F19 waveform only · no sound or printing").w(width - 132.))
    } else {
        example(t)
    };
    col()
        .key("grain-panel")
        .size(w, h)
        .fill(t.panel)
        .padding(12.)
        .scroll(ScrollSpec::default())
        .child(body.child(demo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{self, Panel};
    use rune::{Cx, Env, Runtime};
    use std::{
        path::Path,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn check_import(
        add: impl FnOnce(&mut crate::Score) -> anyhow::Result<rizz_core::TrackId>,
    ) -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Instrument.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let instrument = add(&mut song)?;
        song.reindex();
        let before = song.doc().clone();
        let index = before
            .tracks()
            .iter()
            .position(|t| t.id() == instrument)
            .unwrap();
        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_track(index);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);
        assert!(workspace::mounted(&s, Panel::Grains));
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
            (760., 320.),
            Env::new(true, 1.),
        );
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        rt.frame(0.);
        rt.click("grain-import");
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert_eq!(rt.state.notice, "File selection cancelled");
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("grain-import");
        assert!(rt.file_dialog().is_some());
        rt.state.select_track(usize::from(index == 0));
        rt.resolve_file_dialog(Some(audio.clone())).unwrap();
        // Rune dispatches the answer on the next frame. Keep the changed
        // selection until the callback has rejected the stale destination.
        rt.frame(0.016);
        assert!(rt.state.notice.starts_with("Import cancelled"));
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

        rt.update(|s, tx| {
            s.select_track(index);
            s.position = 1920;
            tx.instant();
        });
        rt.frame(0.016);
        rt.click("grain-import");
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(Some(audio)).unwrap();
        rt.frame(0.016);
        assert!(
            rt.state.song.ctl.browser_import_active(),
            "{}",
            rt.state.notice
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        while rt.state.song.ctl.browser_import_active() {
            rt.update(|s, tx| {
                crate::browser::poll(s, tx);
            });
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let doc = rt.state.song.doc();
        assert_eq!(
            doc.tracks().len(),
            before.tracks().len() + 1,
            "{}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&doc.tracks()[index], &before.tracks()[index]));
        assert!(before.track(doc.tracks()[rt.state.track].id()).is_none());
        assert_eq!(rt.state.selected().unwrap().start().get(), 1920);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn grain_import_preserves_forge_and_its_pattern() -> anyhow::Result<()> {
        check_import(|song| song.ctl.add_forge_track("Gold Finch"))
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn grain_import_keeps_strings_lane_clear_for_print() -> anyhow::Result<()> {
        check_import(|song| {
            let snapshot = song.doc().clone();
            song.ctl.add_manifold_track(&snapshot)
        })
    }

    #[test]
    fn grain_sources_paging_reaches_clip_beyond_30_refuses_offline_generated_and_resets_on_project_swap()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("ManySources.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let audio_track = song.ctl.add_track("Audio Pool")?;
        let first_clip = song.ctl.import_audio(&audio, audio_track, 0)?;
        for i in 1..32 {
            let dup = song.ctl.duplicate_clip(first_clip)?;
            song.ctl.move_clip(dup, i * 480)?;
            if i % 4 == 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        // Add a generated/pattern track (Forge) so generated clips exist in the project.
        let forge_track = song.ctl.add_forge_track("Gold Finch")?;
        // Add an offline audio clip whose backing WAV is removed from peaks.
        let offline_track = song.ctl.add_track("Offline Lane")?;
        let offline_wav = dir.path().join("TempOffline.wav");
        std::fs::copy(&audio, &offline_wav)?;
        let _offline_clip = song.ctl.import_audio(&offline_wav, offline_track, 0)?;
        std::fs::remove_file(&offline_wav)?;
        song.reindex();
        // Drop peaks for the offline track's media to simulate offline media.
        let offline_media = song.doc().track(offline_track).unwrap().clips()[0].media();
        song.peaks.remove(&offline_media);

        let audio_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == audio_track)
            .unwrap();
        let forge_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == forge_track)
            .unwrap();
        let offline_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == offline_track)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        // Select an empty track (track 0) so all 32 audio clips are candidates.
        s.select_track(0);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 360.),
            (760., 360.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        // Page 1 shows Clips 1–3 of 32 (offline & generated excluded!).
        let page_text = |rt: &Runtime<Studio>| -> String {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("grain-sources-page"))
                .and_then(|e| e.text.clone())
                .unwrap_or_default()
        };
        assert!(
            page_text(&rt).contains("of 32 · page 1/11"),
            "{}",
            page_text(&rt)
        );
        assert!(rt.find(&format!("grain-project-{offline_ti}-0")).is_none());
        assert!(rt.find(&format!("grain-project-{forge_ti}-0")).is_none());

        // Keyboard-page forward to page 11 containing clip #32 (index 31).
        for _ in 0..10 {
            rt.update(|_, tx| tx.focus("grain-sources-next", true));
            rt.frame(0.016);
            let enter = rune::KeyEvent::from(rune::Key::Enter);
            rt.key(enter.clone());
            rt.key_up(enter);
            rt.frame(0.016);
        }
        assert!(
            page_text(&rt).contains("Clips 31–32 of 32 · page 11/11"),
            "{}",
            page_text(&rt)
        );
        let clip_32_key = format!("grain-project-{audio_ti}-31");
        assert!(rt.find(&clip_32_key).is_some());

        // Activate clip #32 by keyboard and verify it loads into Granular capture.
        rt.update(|_, tx| tx.focus(clip_32_key.as_str(), true));
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((rt.state.track, rt.state.clip), (audio_ti, 31));

        // Return to chooser, page back with Prev, and verify project swap resets page & invalidates old selection.
        rt.click("grain-sources");
        rt.frame(0.016);
        assert!(page_text(&rt).contains("page 11/11"), "{}", page_text(&rt));
        rt.click("grain-sources-prev");
        rt.frame(0.016);
        assert!(page_text(&rt).contains("page 10/11"), "{}", page_text(&rt));

        let other_path = crate::Controller::create(&dir.path().join("OtherProject.rizz"))?;
        let other_song = crate::Score::load(&other_path, true)?;
        rt.update(|s, tx| {
            s.song = other_song;
            s.session_id = rizz_core::ProjectId::new();
            s.select_track(0);
            super::super::interrupt(s);
            tx.instant();
        });
        rt.frame(0.016);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            0
        );
        assert!(rt.find(&clip_32_key).is_none());
        assert!(rt.find("grain-sources-page").is_none());
        Ok(())
    }

    #[test]
    fn grain_sources_last_page_delete_clamps_page_and_prev_moves_immediately() -> anyhow::Result<()>
    {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("DeleteLastPage.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let audio_track = song.ctl.add_track("Audio Pool")?;
        let first_clip = song.ctl.import_audio(&audio, audio_track, 0)?;
        let mut clip_ids = vec![first_clip];
        for i in 1..10 {
            let dup = song.ctl.duplicate_clip(first_clip)?;
            song.ctl.move_clip(dup, i * 480)?;
            clip_ids.push(dup);
            if i % 4 == 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        song.reindex();
        let audio_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == audio_track)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_track(0);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 360.),
            (760., 360.),
            Env::new(true, 1.),
        );
        rt.frame(0.);

        let page_text = |rt: &Runtime<Studio>| -> String {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("grain-sources-page"))
                .and_then(|e| e.text.clone())
                .unwrap_or_default()
        };
        let is_disabled = |rt: &Runtime<Studio>, key: &str| -> bool {
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key) && e.disabled)
        };

        // 10 candidates -> 4 pages (3 + 3 + 3 + 1). Navigate to page 4/4.
        assert!(
            page_text(&rt).contains("Clips 1–3 of 10 · page 1/4"),
            "{}",
            page_text(&rt)
        );
        for _ in 0..3 {
            rt.click("grain-sources-next");
            rt.frame(0.016);
        }
        assert!(
            page_text(&rt).contains("Clips 10–10 of 10 · page 4/4"),
            "{}",
            page_text(&rt)
        );
        assert!(is_disabled(&rt, "grain-sources-next"));
        assert!(rt.find(&format!("grain-project-{audio_ti}-9")).is_some());

        // Delete the last 4 clips (two pages worth: clips 6..10) so 6 candidates remain (2 pages).
        // Do NOT run poll before clicking Prev so we verify Prev clamps stale page immediately.
        rt.update(|s, tx| {
            for &id in &clip_ids[6..10] {
                s.song.ctl.delete_clip(id).unwrap();
            }
            s.song.reindex();
            tx.instant();
        });
        rt.frame(0.016);
        assert!(
            page_text(&rt).contains("Clips 4–6 of 6 · page 2/2"),
            "{}",
            page_text(&rt)
        );
        assert!(is_disabled(&rt, "grain-sources-next"));
        assert!(!is_disabled(&rt, "grain-sources-prev"));
        assert!(rt.find(&format!("grain-project-{audio_ti}-6")).is_none());
        assert!(rt.find(&format!("grain-project-{audio_ti}-5")).is_some());

        // A single Prev click must immediately move from clamped page 2/2 to page 1/2.
        rt.click("grain-sources-prev");
        rt.frame(0.016);
        assert!(
            page_text(&rt).contains("Clips 1–3 of 6 · page 1/2"),
            "{}",
            page_text(&rt)
        );
        assert!(is_disabled(&rt, "grain-sources-prev"));
        assert!(!is_disabled(&rt, "grain-sources-next"));

        // Page back to 2/2, then delete clips 3..6 so only 3 remain (1 page), run poll to clamp,
        // then undo the 3 deletions and verify page stays at 1/2 (does not jump to stale page).
        rt.click("grain-sources-next");
        rt.frame(0.016);
        assert!(
            page_text(&rt).contains("Clips 4–6 of 6 · page 2/2"),
            "{}",
            page_text(&rt)
        );
        rt.update(|s, tx| {
            for &id in &clip_ids[3..6] {
                s.song.ctl.delete_clip(id).unwrap();
            }
            s.song.reindex();
            super::super::project::poll(s);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.find("grain-sources-page").is_none());
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            0
        );
        rt.update(|s, tx| {
            for _ in 0..3 {
                assert!(s.song.ctl.undo().unwrap());
            }
            s.song.reindex();
            tx.instant();
        });
        rt.frame(0.016);
        assert!(
            page_text(&rt).contains("Clips 1–3 of 6 · page 1/2"),
            "{}",
            page_text(&rt)
        );

        // Select the last remaining clip from page 2/2, verify load, then delete the selected clip.
        rt.click("grain-sources-next");
        rt.frame(0.016);
        rt.poll = Some(crate::poll);
        rt.click(&format!("grain-project-{audio_ti}-5"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((rt.state.track, rt.state.clip), (audio_ti, 5));
        assert_eq!(rt.state.selected().unwrap().id(), clip_ids[5]);

        // Delete the currently selected last clip; selection becomes None safely and page clamps.
        rt.update(|s, tx| {
            s.song.ctl.delete_clip(clip_ids[5]).unwrap();
            s.song.reindex();
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.state.selected().is_none());
        assert!(rt.state.grain_panel.capture.is_none());
        assert!(is_disabled(&rt, "grain-selected-clip"));
        assert!(
            page_text(&rt).contains("Clips 4–5 of 5 · page 2/2"),
            "{}",
            page_text(&rt)
        );
        assert!(rt.find(&format!("grain-project-{audio_ti}-4")).is_some());
        Ok(())
    }

    #[test]
    fn grain_sources_duplicate_names_disambiguate_and_offline_relink_restores_deterministic_order()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("DupAndRelink.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");

        // Create a distinct WAV for the middle track that will go offline and be relinked.
        let donor_wav = dir.path().join("OfflineDonor.wav");
        let mut wav = hound::WavWriter::create(
            &donor_wav,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..4800 {
            let sample = if i % 2 == 0 { 4096i16 } else { -4096i16 };
            wav.write_sample(sample)?;
        }
        wav.finalize()?;

        // Track 1 and Track 3 share the exact track name "Strings" and clip name "Take".
        let t_dup_a = song.ctl.add_track("Strings")?;
        let c_a0 = song.ctl.import_audio(&audio, t_dup_a, 0)?;
        song.ctl.rename_clip(c_a0, "Take")?;
        let c_a1 = song.ctl.duplicate_clip(c_a0)?;
        song.ctl.move_clip(c_a1, 480)?;
        song.ctl.rename_clip(c_a1, "Take")?;

        let t_offline = song.ctl.add_track("Offline Donor")?;
        let c_off = song.ctl.import_audio(&donor_wav, t_offline, 0)?;
        song.ctl.rename_clip(c_off, "Take")?;

        let t_dup_b = song.ctl.add_track("Strings")?;
        let c_b0 = song.ctl.import_audio(&audio, t_dup_b, 0)?;
        song.ctl.rename_clip(c_b0, "Take")?;
        let c_b1 = song.ctl.duplicate_clip(c_b0)?;
        song.ctl.move_clip(c_b1, 480)?;
        song.ctl.rename_clip(c_b1, "Take")?;

        song.reindex();
        let saved_path = dir.path().join("DupAndRelinkSaved.rizz");
        song.ctl.save_as_verified(&saved_path)?;

        let ti_a = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == t_dup_a)
            .unwrap();
        let ti_off = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == t_offline)
            .unwrap();
        let ti_b = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == t_dup_b)
            .unwrap();
        let off_media = song.doc().tracks()[ti_off].clips()[0].media();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_track(0);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 360.),
            (760., 360.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        let candidate_rows = |rt: &Runtime<Studio>| -> Vec<(String, String)> {
            rt.elements()
                .iter()
                .filter(|e| {
                    !e.exiting
                        && e.key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("grain-project-"))
                })
                .map(|e| {
                    (
                        e.key.clone().unwrap_or_default(),
                        e.label.clone().unwrap_or_default(),
                    )
                })
                .collect()
        };

        // Page 1 shows T2 Strings (clips 1, 2) and T3 Offline Donor (clip 1) in exact order.
        let p1 = candidate_rows(&rt);
        assert_eq!(
            p1,
            vec![
                (
                    format!("grain-project-{ti_a}-0"),
                    format!(
                        "Load project audio · T{} · Strings · clip 1 · Take",
                        ti_a + 1
                    ),
                ),
                (
                    format!("grain-project-{ti_a}-1"),
                    format!(
                        "Load project audio · T{} · Strings · clip 2 · Take",
                        ti_a + 1
                    ),
                ),
                (
                    format!("grain-project-{ti_off}-0"),
                    format!(
                        "Load project audio · T{} · Offline Donor · clip 1 · Take",
                        ti_off + 1
                    ),
                ),
            ]
        );

        // Page 2 shows T4 Strings (clips 1, 2) with distinct T4 labels despite duplicate names.
        rt.click("grain-sources-next");
        rt.frame(0.016);
        let p2 = candidate_rows(&rt);
        assert_eq!(
            p2,
            vec![
                (
                    format!("grain-project-{ti_b}-0"),
                    format!(
                        "Load project audio · T{} · Strings · clip 1 · Take",
                        ti_b + 1
                    ),
                ),
                (
                    format!("grain-project-{ti_b}-1"),
                    format!(
                        "Load project audio · T{} · Strings · clip 2 · Take",
                        ti_b + 1
                    ),
                ),
            ]
        );
        // Every displayed label across both pages is unique.
        let unique_labels: std::collections::BTreeSet<_> =
            p1.iter().chain(p2.iter()).map(|(_, l)| l.clone()).collect();
        assert_eq!(unique_labels.len(), 5);

        // Selecting T4 Strings clip 1 loads that exact ClipId (c_b0), not T2 Strings clip 1 (c_a0).
        rt.click(&format!("grain-project-{ti_b}-0"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((rt.state.track, rt.state.clip), (ti_b, 0));
        assert_eq!(rt.state.selected().unwrap().id(), c_b0);

        // Return to Sources: selection banner disambiguates T4, and T2 Strings clip 1 remains listed.
        rt.click("grain-sources");
        rt.frame(0.016);
        let sel_text = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("grain-selection"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert_eq!(
            sel_text,
            format!(
                "Selected clip · Audio · T{} · Strings · #1 · Take",
                ti_b + 1
            )
        );

        // Simulate offline exclusion in-session: removing offline peaks hides T3 without corrupting selection.
        rt.update(|s, tx| {
            s.song.peaks.remove(&off_media);
            tx.instant();
        });
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), c_b0);
        assert!(rt.find(&format!("grain-project-{ti_off}-0")).is_none());
        let offline_rows = candidate_rows(&rt);
        assert_eq!(
            offline_rows
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            vec![
                format!("grain-project-{ti_a}-0"),
                format!("grain-project-{ti_a}-1"),
                format!("grain-project-{ti_b}-1"),
            ]
        );

        // Real filesystem move + Repair relink + cold reopen.
        let relocated_dir = dir.path().join("relocated");
        std::fs::create_dir_all(&relocated_dir)?;
        let relocated_wav = relocated_dir.join("OfflineDonor.wav");
        std::fs::rename(&donor_wav, &relocated_wav)?;
        assert!(crate::Score::load(&saved_path, true).is_err());

        let mut repair = rizzdaw_rune::controller::relink::Repair::inspect(&saved_path)?
            .expect("expected missing media repair");
        assert_eq!(repair.issues().len(), 1);
        assert_eq!(repair.issues()[0].media.id(), off_media);
        assert!(
            repair.locate(0, &audio).is_err(),
            "wrong bytes must be rejected by relink"
        );
        repair.locate(0, &relocated_wav)?;
        let relinked_path = repair.publish(48_000)?;

        // Open the relinked project, keep selection on T4 Strings clip 1, and verify T3 reappears in exact order.
        let relinked_song = crate::Score::load(&relinked_path, true)?;
        let mut s2 = Studio::new(relinked_song);
        s2.switch(crate::Page::Arrange);
        s2.layout = Default::default();
        s2.select_clip(ti_b, 0);
        workspace::open(&mut s2);
        workspace::activate_editor(&mut s2, Panel::Grains);

        let mut rt2 = Runtime::new(
            s2,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 360.),
            (760., 360.),
            Env::new(true, 1.),
        );
        rt2.poll = Some(crate::poll);
        rt2.frame(0.);
        assert_eq!(rt2.state.selected().unwrap().id(), c_b0);
        let relinked_p1 = candidate_rows(&rt2);
        assert_eq!(
            relinked_p1
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            vec![
                format!("grain-project-{ti_a}-0"),
                format!("grain-project-{ti_a}-1"),
                format!("grain-project-{ti_off}-0"),
            ]
        );
        // Clicking the relinked donor loads its verified PCM cleanly.
        rt2.click(&format!("grain-project-{ti_off}-0"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt2.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < deadline, "{}", rt2.state.notice);
            rt2.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((rt2.state.track, rt2.state.clip), (ti_off, 0));
        assert_eq!(rt2.state.selected().unwrap().id(), c_off);
        Ok(())
    }
}
