//! Arrange owns selection. Even a resident waveform is only a candidate:
//! every choice goes through the same explicit, verified clip request.
use super::{
    Capture, Origin, Studio, Tokens, button, button_tx, load, project, reference, request_clip,
};
use crate::design::{CAPTION, LABEL, SECTION};
use rune::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};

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
            "Selected clip · {} · {} · #{} · {}",
            if project::generated(clip) {
                "Pattern"
            } else {
                "Audio"
            },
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
    if s.selected()
        .and_then(|clip| clip.passthrough().as_json())
        .is_some_and(|raw| {
            raw.contains(rizzdaw_rune::controller::manifold::grain_voice::print::recipe::KEY)
        })
    {
        body = body.child(button(t, "grain-recall", "Recall recipe", "Verify the original grain source and restore the print settings", 124., move |s| {
            if s.session_id == session && s.song.ctl.document_revision() == revision && s.selected().map(|c| c.id()) == selected_id {
                project::recall(s);
            }
        }).press_on_return().disabled(s.grain_panel.loader.waiting() || s.grain_panel.instrument.busy() || s.song.ctl.browser_import_active())
            .help("Restore the original crop, sound and phrase or MIDI snapshot. Print creates another take at the playhead. Load selected uses the WAV instead."));
    }
    // A bounded set of shortcuts; the full arrangement remains selectable.
    let candidates = s
        .song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .flat_map(|(ti, track)| {
            track
                .clips()
                .iter()
                .enumerate()
                .map(move |(ci, c)| (ti, ci, track, c))
        })
        .take(64)
        .filter(|(_, _, _, clip)| {
            Some(clip.id()) != selected_id && s.song.peaks.contains_key(&clip.media())
        })
        .take(8)
        .filter(|(_, _, _, clip)| project::unavailable(s, clip).is_none())
        .take(3);
    for (ti, ci, track, clip) in candidates {
        let id = clip.id();
        let face = format!(
            "Load project audio · {} · clip {} · {}",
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
                        .is_some_and(|c| c.id() == id)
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
}
