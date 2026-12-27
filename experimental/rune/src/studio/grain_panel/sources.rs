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
        || s.performance_take.active()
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

#[derive(Clone, Copy, PartialEq)]
enum Destination {
    Sources,
    Demo,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Replacement {
    session: rizz_core::ProjectId,
    revision: u64,
    destination: Destination,
}

pub(super) fn edited(s: &Studio) -> bool {
    #[cfg(feature = "manifold-experimental")]
    return s.grain_preview_edited();
    #[cfg(not(feature = "manifold-experimental"))]
    s.grain_panel.capture.as_ref().is_some_and(|c| {
        matches!(&c.origin, Origin::Clip { crop, .. } if crop.current != crop.bounds
            || c.preview.position != c.original.position || c.preview.spray != c.original.spray
            || s.grain_panel.entry.is_some() || s.grain_panel.ui.drag.is_some())
    })
}

fn replacing_blocked(s: &Studio) -> bool {
    // A texture entry cancels on blur, before a button press is dispatched.
    #[cfg(feature = "manifold-experimental")]
    if super::print_pending(s) || s.grain_panel.texture_edit.is_some() {
        return true;
    }
    s.prompt.is_some() || s.song.ctl.browser_import_active() || s.grain_panel.loader.waiting()
}

impl Replacement {
    fn current(self, s: &Studio) -> bool {
        self.session == s.session_id && super::editor::current(s, self.revision)
    }

    fn apply(self, s: &mut Studio) {
        match self.destination {
            Destination::Sources => load(s),
            Destination::Demo => reference(s),
        }
    }

    fn request(self, s: &mut Studio) {
        if !self.current(s) || replacing_blocked(s) || s.grain_panel.replacement.is_some() {
            return;
        }
        if !edited(s) {
            return self.apply(s);
        }
        // Retire only the audition. A panel interrupt would erase draft entries.
        #[cfg(feature = "manifold-experimental")]
        s.retire_grain_audition();
        s.grain_panel.replacement = Some(self);
    }

    pub(super) fn keep(self, s: &mut Studio, tx: &mut Tx) {
        if s.grain_panel.replacement == Some(self) {
            s.grain_panel.replacement = None;
            tx.focus_when_shown(
                match self.destination {
                    Destination::Sources => "grain-sources",
                    Destination::Demo => "grain-reference",
                },
                true,
            );
        }
    }

    fn discard(self, s: &mut Studio) {
        if s.grain_panel.replacement != Some(self)
            || !self.current(s)
            || !crate::workspace::mounted(s, crate::workspace::Panel::Grains)
            || replacing_blocked(s)
            || !edited(s)
        {
            return;
        }
        #[cfg(feature = "manifold-experimental")]
        s.grain_panel.instrument.discard_performance();
        self.apply(s);
    }

    pub(super) fn view(self, s: &Studio, t: Tokens, w: f32, h: f32) -> El {
        let question = match self.destination {
            Destination::Sources => "Discard preview edits and choose another source?",
            Destination::Demo => "Discard preview edits and open the silent demo?",
        };
        #[cfg(feature = "manifold-experimental")]
        let detail = "Use Print WAV to keep a take before switching. Saving the song won’t keep these edits.";
        #[cfg(not(feature = "manifold-experimental"))]
        let detail = "Switching clears the crop, position and spray for this preview.";
        let keep = button_tx(
            t,
            "grain-source-keep",
            "Keep editing",
            "Keep editing this preview",
            124.,
            move |s, tx| self.keep(s, tx),
        )
        .press_on_return()
        .on_mount(|_: &mut Studio, tx| tx.focus("grain-source-keep", true));
        let discard = button(
            t,
            "grain-source-discard",
            "Discard edits",
            question,
            124.,
            move |s| self.discard(s),
        )
        .press_on_return()
        .disabled(replacing_blocked(s));
        let width = (w - 24.).clamp(256., 524.);
        col()
            .key("grain-source-confirm")
            .size(w, h)
            .fill(t.panel)
            .padding(12.)
            .gap(8.)
            .scroll(ScrollSpec::default())
            .on_key_preview(move |s: &mut Studio, ev, tx| {
                if ev.key != rune::Key::Escape {
                    return false;
                }
                self.keep(s, tx);
                tx.instant();
                true
            })
            .child(text(question).font(SECTION).color(t.text).w(width).wrap())
            .child(
                text(detail)
                    .font(CAPTION)
                    .color(t.secondary)
                    .w(width)
                    .wrap(),
            )
            .child(row().gap(8.).child(keep).child(discard))
    }
}

pub(super) fn paused(s: &Studio, t: Tokens, w: f32, h: f32, track: usize) -> El {
    let session = s.session_id;
    let revision = s.grain_panel.revision;
    let blocked = |s: &Studio| replacing_blocked(s) || s.performance_take.active();
    let owner = move |s: &Studio| {
        if session != s.session_id
            || revision != s.grain_panel.revision
            || !crate::workspace::mounted(s, crate::workspace::Panel::Grains)
            || blocked(s)
        {
            return None;
        }
        project::paused_source(s)
    };
    let resume = button_tx(
        t,
        "grain-return",
        "Return to clip",
        "Select the source clip and resume editing",
        136.,
        move |s, tx| {
            if let Some((ti, ci)) = owner(s) {
                super::interrupt(s);
                s.select_clip(ti, ci);
                s.reveal_track();
                tx.focus_when_shown("grain-sources", true);
            }
        },
    )
    .press_on_return()
    .disabled(blocked(s));
    let discard = button_tx(
        t,
        "grain-discard-paused",
        "Discard edits",
        "Discard this preview and choose audio",
        124.,
        move |s, tx| {
            if owner(s).is_some() {
                #[cfg(feature = "manifold-experimental")]
                s.grain_panel.instrument.discard_performance();
                load(s);
                tx.focus_when_shown("grain-reference", true);
            }
        },
    )
    .press_on_return()
    .disabled(blocked(s));
    let title = format!(
        "Preview paused · {:02} {}",
        track + 1,
        s.song.doc().tracks()[track].name()
    );
    let width = (w - 24.).max(268.);
    col()
        .key("grain-paused")
        .size(w, h)
        .fill(t.panel)
        .padding(12.)
        .gap(8.)
        .scroll(ScrollSpec::default())
        .child(text(title).font(SECTION).color(t.text).w(width).wrap())
        .child(
            text("Your edits stay with the original clip. Return to edit or print them.")
                .font(CAPTION)
                .color(t.secondary)
                .w(width)
                .wrap(),
        )
        .child(row().gap(8.).child(resume).child(discard))
}

fn example(t: Tokens, action: impl Fn(&mut Studio) + 'static) -> El {
    button(
        t,
        "grain-reference",
        "Silent demo",
        "Show the silent F19 waveform example",
        124.,
        action,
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
            // A stale chooser or demo button cannot supersede a clip editor.
            if id.is_some()
                && id == s.selected().map(|c| c.id())
                && blocked(s).is_none()
                && !edited(s)
            {
                request_clip(s);
            }
        },
    )
    .help(help)
    .press_on_return()
    .disabled(reason.is_some())
}

pub(super) fn bar(s: &Studio, t: Tokens, c: &Capture) -> El {
    let replace = move |destination| Replacement {
        session: s.session_id,
        revision: c.preview.data_revision,
        destination,
    };
    let sources = replace(Destination::Sources);
    let demo = replace(Destination::Demo);
    let busy = replacing_blocked(s);
    row()
        .gap(8.)
        .child(
            button(
                t,
                "grain-sources",
                "Sources…",
                "Close this preview and choose another source",
                124.,
                move |s| sources.request(s),
            )
            .help("Discard this crop and texture to choose project audio or import a file.")
            .press_on_return()
            .disabled(busy),
        )
        .child(match c.origin {
            Origin::Reference { .. } => selected(s, t, blocked(s)),
            Origin::Clip { .. } => example(t, move |s| demo.request(s)).disabled(busy),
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
    let take_blocks_import = new_track && s.performance_take.active();
    let guidance = if take_blocks_import {
        "Keep or discard the MIDI take before importing onto a new track."
    } else if new_track {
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
    .disabled(
        take_blocks_import || s.grain_panel.loader.waiting() || s.song.ctl.browser_import_active(),
    );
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
            if s.session_id == session && s.song.ctl.document_revision() == revision && s.selected().map(|c| c.id()) == selected_id && !edited(s) {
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
        let prev = button_tx(
            t,
            "grain-sources-prev",
            "Prev",
            "Previous page of project audio clips",
            64.,
            move |s, tx| {
                if s.session_id == session && s.song.ctl.document_revision() == revision {
                    let cur = s.grain_panel.sources.page_for(session).min(pages - 1);
                    let next_page = cur.saturating_sub(1);
                    s.grain_panel.sources.set_page(session, next_page);
                    tx.scroll_into_view_in("grain-panel", "grain-sources-page");
                    if next_page == 0 && pages > 1 {
                        tx.focus("grain-sources-next", true);
                    }
                }
            },
        )
        .on_focus_change(|_: &mut Studio, focused, tx| {
            if focused {
                tx.scroll_into_view_in("grain-panel", "grain-sources-page");
            }
        })
        .press_on_return()
        .disabled(page == 0);
        let next = button_tx(
            t,
            "grain-sources-next",
            "Next",
            "Next page of project audio clips",
            64.,
            move |s, tx| {
                if s.session_id == session && s.song.ctl.document_revision() == revision {
                    let cur = s.grain_panel.sources.page_for(session).min(pages - 1);
                    let next_page = (cur + 1).min(pages - 1);
                    s.grain_panel.sources.set_page(session, next_page);
                    tx.scroll_into_view_in("grain-panel", "grain-sources-page");
                    if next_page + 1 >= pages && pages > 1 {
                        tx.focus("grain-sources-prev", true);
                    }
                }
            },
        )
        .on_focus_change(|_: &mut Studio, focused, tx| {
            if focused {
                tx.scroll_into_view_in("grain-panel", "grain-sources-page");
            }
        })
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
        let key = format!("grain-project-{ti}-{ci}");
        let reveal_key = key.clone();
        let pick = button(t, &key, &face, &face, width, move |s| {
            if session == s.session_id
                && revision == s.song.ctl.document_revision()
                && !edited(s)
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
        })
        .on_focus_change(move |_: &mut Studio, focused, tx| {
            if focused {
                tx.scroll_into_view_in("grain-panel", reveal_key.clone());
            }
        })
        .press_on_return()
        .disabled(s.grain_panel.loader.waiting() || s.song.ctl.browser_import_active())
        .help(format!("Select in Arrange and verify · {face}"));
        body = body.child(pick);
    }
    let demo = example(t, |s| {
        if s.grain_panel.capture.is_none() {
            reference(s);
        }
    });
    let demo = if width >= 480. {
        row()
            .gap(8.)
            .center_y()
            .child(demo)
            .child(note("F19 waveform only · no sound or printing").w(width - 132.))
    } else {
        demo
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

    #[test]
    fn mounted_grain_source_replacement_requires_a_decision_for_each_destination()
    -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        assert!(s.null);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_clip(0, 0);
        let clip = s.selected().unwrap().id();
        let doc = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let mut rt = Runtime::new(s, crate::view, (1600., 920.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(crate::commands::open_grains);
        rt.frame(0.016);
        assert!(workspace::mounted(&rt.state, Panel::Grains));
        let load_selected = |rt: &mut Runtime<Studio>| {
            rt.click("grain-selected-clip");
            let deadline = Instant::now() + Duration::from_secs(15);
            while rt.state.grain_panel.loader.waiting() {
                rt.update(|s, tx| {
                    workspace::sync(s, tx);
                });
                assert!(Instant::now() < deadline, "{}", rt.state.notice);
                std::thread::sleep(Duration::from_millis(5));
            }
            rt.frame(0.016);
            assert!(rt.find("grain-sources").is_some());
            assert!(matches!(
                rt.state.grain_panel.capture.as_ref().unwrap().origin,
                Origin::Clip { .. }
            ));
            assert!(!edited(&rt.state));
        };
        load_selected(&mut rt);
        rt.click("grain-start-more");
        rt.frame(0.016);
        let preview = rt
            .state
            .grain_panel
            .capture
            .as_ref()
            .unwrap()
            .preview
            .clone();
        assert!(preview.crop_start > 0.);
        for trigger in ["grain-sources", "grain-reference"] {
            rt.click(trigger);
            rt.frame(0.016);
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("grain-source-keep"));
            assert!(rt.find("grain-source-discard").is_some());
            assert!(rt.state.prompt.is_none() && !rt.state.grain_panel.loader.waiting());
            if trigger == "grain-sources" {
                rt.click("grain-source-keep");
            } else {
                let escape = rune::KeyEvent::from(rune::Key::Escape);
                rt.key(escape.clone());
                rt.key_up(escape);
            }
            rt.frame(0.016);
            assert!(
                rt.state.grain_panel.replacement.is_none(),
                "still deciding {trigger}"
            );
            assert_eq!(
                rt.state.grain_panel.capture.as_ref().unwrap().preview,
                preview
            );
        }

        rt.click("grain-reference");
        rt.frame(0.016);
        rt.click("grain-source-discard");
        rt.frame(0.016);
        assert!(rt.find("wui-cloud-f19-surface").is_some());
        load_selected(&mut rt);
        // A phrase alone needs a decision, even with an untouched waveform.
        #[cfg(feature = "manifold-experimental")]
        rt.click("grain-use-phrase");
        #[cfg(not(feature = "manifold-experimental"))]
        rt.click("grain-spray-more");
        rt.frame(0.016);
        rt.click("grain-sources");
        rt.frame(0.016);
        let stale = rt.state.grain_panel.replacement.unwrap();
        rt.update(|s, tx| {
            super::super::interrupt(s);
            stale.discard(s);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(edited(&rt.state));
        assert!(rt.state.grain_panel.replacement.is_none());
        rt.click("grain-sources");
        rt.frame(0.016);
        rt.click("grain-source-discard");
        rt.frame(0.016);
        assert!(rt.find("grain-route").is_some());
        assert!(rt.state.grain_panel.capture.is_none());
        load_selected(&mut rt);
        assert_eq!(rt.state.selected().unwrap().id(), clip);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    fn import_panel(
        root: &Path,
        add: impl FnOnce(&mut crate::Score) -> anyhow::Result<rizz_core::TrackId>,
    ) -> anyhow::Result<Runtime<Studio>> {
        let path = crate::Controller::create(&root.join("Instrument.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let instrument = add(&mut song)?;
        song.reindex();
        let index = song
            .doc()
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
        rt.frame(0.);
        Ok(rt)
    }

    #[test]
    fn grain_new_track_import_rechecks_direct_midi_take_on_chooser_return() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = import_panel(dir.path(), |song| song.ctl.add_live_forge_track("Ballast"))?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let lane = rt.state.track;
        rt.click("grain-import");
        assert!(rt.file_dialog().is_some());
        // Hold the chooser answer until Record owns the unchanged destination.
        rt.update(|s, tx| {
            crate::performance_take::record(s);
            tx.instant();
        });
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        rt.resolve_file_dialog(Some(audio)).unwrap();
        rt.frame(0.016);
        assert!(rt.state.notice.starts_with("Import cancelled"));
        assert!(rt.elements().iter().any(|e| !e.exiting
            && e.key.as_deref() == Some("grain-import")
            && e.disabled
            && e.help.as_deref().is_some_and(|h| h.contains("MIDI take"))));
        // Invoke the callback directly as if an enabled press were still held.
        rt.update(import_new_track);
        assert!(rt.state.notice.contains("take"));
        assert!(rt.file_dialog().is_none());
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(rt.state.performance_take.recording());
        assert_eq!(rt.state.track, lane);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    fn check_import(
        add: impl FnOnce(&mut crate::Score) -> anyhow::Result<rizz_core::TrackId>,
    ) -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = import_panel(dir.path(), add)?;
        let before = rt.state.song.doc().clone();
        let index = rt.state.track;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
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
    fn grain_sources_keyboard_paging_keeps_selection_visible_hands_off_boundary_focus_and_clamps_last_page_delete()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("PagingVisibility.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let audio_track = song.ctl.add_track("Shared")?;
        let first_clip = song.ctl.import_audio(&audio, audio_track, 0)?;
        let mut clip_ids = vec![first_clip];
        for i in 1..7 {
            let dup = song.ctl.duplicate_clip(first_clip)?;
            song.ctl.move_clip(dup, i * 480)?;
            clip_ids.push(dup);
            if i % 4 == 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let sibling_track = song.ctl.add_track("Shared")?;
        let _sibling_clip = song.ctl.import_audio(&audio, sibling_track, 0)?;
        song.reindex();
        let audio_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == audio_track)
            .unwrap();
        let sibling_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == sibling_track)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_track(0);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);

        // Compact height forces "grain-panel" to scroll.
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 560., 220.),
            (560., 220.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        let focused_key = |rt: &Runtime<Studio>| -> Option<String> {
            rt.elements()
                .iter()
                .find(|e| e.focused)
                .and_then(|e| e.key.clone())
        };
        let visible_in_panel = |rt: &Runtime<Studio>, key: &str| -> bool {
            let elems = rt.elements();
            let Some(panel) = elems
                .iter()
                .find(|e| e.key.as_deref() == Some("grain-panel"))
            else {
                return false;
            };
            let Some(item) = elems.iter().find(|e| e.key.as_deref() == Some(key)) else {
                return false;
            };
            item.rect[1] >= panel.rect[1] - 1.0
                && item.rect[1] + item.rect[3] <= panel.rect[1] + panel.rect[3] + 1.0
        };
        let press_enter = |rt: &mut Runtime<Studio>| {
            let enter = rune::KeyEvent::from(rune::Key::Enter);
            rt.key(enter.clone());
            rt.key_up(enter);
            rt.frame(0.016);
        };

        // 8 candidates => 3 pages (3, 3, 2). Keyboard-page to the last page.
        rt.update(|_, tx| tx.focus("grain-sources-next", true));
        rt.frame(0.016);
        press_enter(&mut rt);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            1
        );
        assert!(visible_in_panel(&rt, "grain-sources-page"));

        press_enter(&mut rt);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            2
        );
        // Reaching the last page disables Next and hands focus to Prev.
        assert_eq!(focused_key(&rt).as_deref(), Some("grain-sources-prev"));
        assert!(visible_in_panel(&rt, "grain-sources-page"));

        // Duplicate track names are disambiguated with 1-based T{} prefixes.
        let last_sibling_key = format!("grain-project-{sibling_ti}-0");
        let last_audio_key = format!("grain-project-{audio_ti}-6");
        let sibling_face = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(last_sibling_key.as_str()))
            .and_then(|e| e.label.clone())
            .unwrap_or_default();
        let audio_face = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(last_audio_key.as_str()))
            .and_then(|e| e.label.clone())
            .unwrap_or_default();
        assert!(
            sibling_face.contains(&format!("T{}", sibling_ti + 1)),
            "{sibling_face}"
        );
        assert!(
            audio_face.contains(&format!("T{}", audio_ti + 1)),
            "{audio_face}"
        );

        // Focusing a candidate on the last page scrolls it into view inside grain-panel.
        rt.update(|_, tx| tx.focus(last_sibling_key.as_str(), true));
        rt.frame(0.016);
        rt.frame(0.016);
        let elems = rt.elements();
        let panel = elems
            .iter()
            .find(|e| e.key.as_deref() == Some("grain-panel"))
            .map(|e| e.rect);
        let item = elems
            .iter()
            .find(|e| e.key.as_deref() == Some(last_sibling_key.as_str()))
            .map(|e| e.rect);
        assert!(
            visible_in_panel(&rt, &last_sibling_key),
            "panel={panel:?} item={item:?}"
        );

        // Keyboard-page back to page 1; disabling Prev hands focus to Next.
        rt.update(|_, tx| tx.focus("grain-sources-prev", true));
        rt.frame(0.016);
        press_enter(&mut rt);
        press_enter(&mut rt);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            0
        );
        assert_eq!(focused_key(&rt).as_deref(), Some("grain-sources-next"));

        // Jump to page 3, delete the last 2 clips so only 2 pages remain; poll clamps page to 1.
        press_enter(&mut rt);
        press_enter(&mut rt);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            2
        );
        rt.update(|s, _| {
            let _ = s.song.ctl.delete_clip(clip_ids[6]);
            let sib_id = s.song.doc().tracks()[sibling_ti].clips()[0].id();
            let _ = s.song.ctl.delete_clip(sib_id);
            s.song.reindex();
        });
        rt.frame(0.016);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            1
        );
        // Immediate Prev moves cleanly to page 0 without swallowing a click.
        rt.click("grain-sources-prev");
        rt.frame(0.016);
        assert_eq!(
            rt.state.grain_panel.sources.page_for(rt.state.session_id),
            0
        );
        Ok(())
    }
}
