//! Compose's fixed sound pane when the selection belongs to another editor.
//! Navigation is always explicit. Only the normal create chooser can add a track.
use super::{Panel, Studio, activate_editor, menu_open, mounted, open_chooser};
use crate::design::{LABEL, SECTION};
use crate::fx::{Selection, Source};
use rune::{El, Tx, col, el, row, text};

const CREATE: &str = "compose-source-create";

pub(super) fn view(s: &Studio, source: Source, w: f32, h: f32) -> El {
    let (title, detail, destination) = match source {
        #[cfg(feature = "manifold-experimental")]
        Source::Strings
            if s.song
                .doc()
                .tracks()
                .get(s.track)
                .is_some_and(|t| !t.clips().is_empty())
                && !crate::native_part::discovery::busy(s) =>
        {
            (
                "Strings",
                "Inspect the clips on this Strings track in Piano Roll.",
                Some(Panel::Notes),
            )
        }
        #[cfg(feature = "manifold-experimental")]
        Source::Strings => (
            "Strings",
            "Edit this part in Strings. For Forge, use a separate track.",
            Some(Panel::Strings),
        ),
        #[cfg(feature = "manifold-experimental")]
        Source::UnsupportedStrings => (
            "Unsupported Strings part",
            "Original preserved. Use a separate track for Forge.",
            None,
        ),
        Source::Drums => (
            "Drum Rack",
            "Edit the steps in Drums. For Forge, use a separate track.",
            Some(Panel::Drums),
        ),
        Source::UnavailableDrums(reason) => ("Drum Rack", reason, None),
        Source::Synth => (
            "Clip synth",
            "Choose a Forge preset in Sounds to keep these MIDI notes.",
            Some(Panel::Sounds),
        ),
        Source::Audio => (
            "Audio clip",
            "Inspect this clip in Audio. For Forge, use a separate track.",
            Some(Panel::Audio),
        ),
        Source::Pattern => (
            "Pattern",
            "View notes in Piano Roll. For Forge, use a separate track.",
            Some(Panel::Notes),
        ),
        Source::Empty => (
            "No clip selected",
            "Select a Forge track or create one to start a part.",
            None,
        ),
        Source::Frozen => (
            "Frozen track",
            "Thaw this track to edit it or create a separate Forge track.",
            None,
        ),
        Source::Locked => (
            "Locked track",
            "Unlock this track to edit it or create a separate Forge track.",
            None,
        ),
        Source::UnsupportedForge => (
            "Unsupported Forge data",
            "Original preserved. Use a separate track for Forge.",
            None,
        ),
        Source::NoTrack | Source::Forge => (
            "Forge",
            "Select a Forge track or create one to start a part.",
            None,
        ),
    };
    notice(s, w, h, title, detail, destination, true)
}

#[cfg(feature = "manifold-experimental")]
pub(super) fn companion(s: &Studio, hint: &'static str, w: f32, h: f32) -> El {
    // The companion must never mount a second score or bypass a draft.
    let notes = !mounted(s, Panel::Notes)
        && !crate::native_part::print_pending(s)
        && !crate::native_part::draft_pending(s)
        && s.song
            .doc()
            .tracks()
            .get(s.track)
            .is_some_and(|t| !t.clips().is_empty());
    notice(
        s,
        w,
        h,
        "Strings",
        hint,
        notes.then_some(Panel::Notes),
        false,
    )
}

fn notice(
    s: &Studio,
    w: f32,
    h: f32,
    title: &'static str,
    detail: &'static str,
    destination: Option<Panel>,
    offer_track: bool,
) -> El {
    let t = s.direction().tokens();
    let heading = match s.song.doc().tracks().get(s.track) {
        Some(track) => format!("{title}   ·   {:02}  {}", s.track + 1, track.name()),
        None => title.to_owned(),
    };
    let width = (w - 32.).clamp(1., 440.);
    let mut body = col()
        .w(width)
        .gap(if h >= 128. { 10. } else { 4. })
        .child(
            text(heading.clone())
                .key("compose-source-title")
                .font(SECTION)
                .color(t.text)
                .max_w(width)
                .truncate()
                .help_when_truncated(heading.clone()),
        )
        .child(
            text(detail)
                .key("compose-source-detail")
                .font(LABEL)
                .color(t.secondary)
                .w(width)
                .wrap(),
        );

    let selection = Selection::capture(s);
    let session = s.session_id;
    let revision = s.workspace.add_model.revision;
    let current = move |s: &Studio| {
        selection.current(s)
            && session == s.session_id
            && revision == s.workspace.add_model.revision
            && mounted(s, Panel::Forge)
            && !menu_open(s)
            && !crate::forge::editing(s)
            && !s.automation.active()
            && s.prompt.is_none()
            && !s.project_path.active()
    };
    let face = |key: &'static str, label: String, primary: bool| {
        t.interactive(
            el().key(key)
                .role("button")
                .label(label.clone())
                .size(152., 30.)
                .center()
                .radius(t.control_radius)
                .fill(if primary { t.accent } else { t.raised })
                .child(
                    text(label)
                        .font(LABEL)
                        .color(if primary { t.background } else { t.text }),
                ),
        )
        .press_on_return()
        .disabled(s.automation.active())
    };
    let mut actions = row().gap(8.);
    if let Some(panel) = destination {
        let current = current.clone();
        let verb = if mounted(s, panel) { "Focus" } else { "Open" };
        actions = actions.child(
            face(
                "compose-source-open",
                format!("{verb} {}", panel.title()),
                true,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if current(s) {
                    activate_editor(s, panel);
                    if panel != Panel::Sounds {
                        tx.focus_when_shown(format!("wui-tab-{}", panel.key()), true);
                    }
                    tx.instant();
                }
            }),
        );
    }
    let add =
        offer_track && s.song.ctl.extensions().newer_schema.is_none() && !crate::forge::pending(s);
    #[cfg(feature = "manifold-experimental")]
    let add = add && !crate::native_part::discovery::busy(s);
    if add {
        actions = actions.child(
            face(CREATE, "Create track…".into(), destination.is_none())
                .help("Choose Forge to start a separate instrument track")
                .has_popup(rune::HasPopup::Menu)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if current(s) {
                        open_chooser(s, tx, session, revision, CREATE);
                    }
                }),
        );
    }
    if destination.is_some() || add {
        body = body.child(actions);
    }
    el().key("compose-source")
        .role("group")
        .label(format!("{heading}. {detail}"))
        .size(w, h)
        .center()
        .fill(t.panel)
        .radius(t.panel_radius)
        .child(body)
}

#[cfg(all(test, feature = "manifold-experimental"))]
mod tests {
    use super::*;
    use crate::{Controller, Palette, Score, native_part, workspace};
    use rune::{Env, Key, KeyEvent, Runtime};
    use std::sync::Arc;

    fn settle(rt: &mut Runtime<Studio>) {
        rt.settle_all();
        rt.frame(0.016);
    }

    #[test]
    fn narrow_chooser_returns_to_the_notice_without_a_toolbar_trigger() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Narrow.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        s.switch(crate::Page::Arrange);
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        s.layout.float_editor = false;
        workspace::open(&mut s);
        native_part::capture_strings(&mut s);
        workspace::show(&mut s, Panel::Forge, true);
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx| {
                let p = Palette::new(s.style, 1280., 720., 1.);
                workspace::view(s, cx, &p, 440., 360.)
            },
            (440., 360.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        settle(&mut rt);
        for toggle in [false, true] {
            assert!(rt.find(workspace::ADD_TRIGGER).is_none());
            rt.click(CREATE);
            settle(&mut rt);
            assert!(menu_open(&rt.state));
            if toggle {
                let key = format!("wui-ct-{}-trigger", rt.state.workspace.add_model.key);
                rt.click(&key);
            } else {
                rt.update(|s, tx| assert!(workspace::escape(s, tx)));
            }
            settle(&mut rt);
            assert!(!menu_open(&rt.state));
            assert_eq!(rt.presented_focus_key(), Some(CREATE));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn strings_navigation_and_create_cancel_preserve_part_and_explicit_layout() -> anyhow::Result<()>
    {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Part.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        s.switch(crate::Page::Arrange);
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        s.layout.float_editor = false;
        workspace::open(&mut s);
        native_part::capture_strings(&mut s);
        activate_editor(&mut s, Panel::Notes);
        let selected = (s.track, s.clip);
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx| {
                let p = Palette::new(s.style, 1280., 720., 1.);
                workspace::view(s, cx, &p, 1120., 360.)
            },
            (1120., 360.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        settle(&mut rt);
        assert!(mounted(&rt.state, Panel::Notes));
        assert!(!mounted(&rt.state, Panel::Strings));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("compose-source-open")
                    && e.label.as_deref() == Some("Open Strings"))
        );
        let [left, top, width, height] = rt.presented("compose-pane-forge").unwrap().0;
        for key in [
            "compose-source-title",
            "compose-source-detail",
            "compose-source-open",
            "compose-source-create",
        ] {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            assert!(
                x >= left && x + w <= left + width && y >= top && y + h <= top + height,
                "{key}"
            );
        }
        rt.update(|_, tx| tx.focus("compose-source-open", true));
        settle(&mut rt);
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        settle(&mut rt);
        assert!(mounted(&rt.state, Panel::Strings));
        assert_eq!(rt.presented_focus_key(), Some("wui-tab-strings"));
        assert!(rt.find("part-0-0").is_some());
        assert!(rt.find("compose-source").is_none());
        rt.click("compose-forge");
        settle(&mut rt);
        assert!(workspace::maximized(&rt.state));
        assert!(rt.find("part-0-0").is_none());
        rt.click("compose-source-create");
        settle(&mut rt);
        assert!(menu_open(&rt.state));
        rt.update(|s, tx| assert!(workspace::escape(s, tx)));
        settle(&mut rt);
        assert!(!menu_open(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some(CREATE));
        assert!(workspace::maximized(&rt.state));
        rt.click("compose-forge");
        settle(&mut rt);
        assert!(rt.find("part-0-0").is_some());
        assert_eq!((rt.state.track, rt.state.clip), selected);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
