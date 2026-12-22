use super::{Score, Studio, studio_key, studio_key_capture, view};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime, accesskit::Role};
use std::{path::Path, sync::Arc};

fn mounted() -> anyhow::Result<Runtime<Studio>> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/Afterglow.rizz.json");
    let mut studio = Studio::new(Score::load(&path, true)?);
    studio.ui_zoom = 1.;
    #[cfg(feature = "workspace-experimental")]
    {
        studio.layout.bottom_open = true;
        studio.layout.bottom_tab = crate::layout::BottomTab::Editor;
        crate::workspace::open(&mut studio);
    }
    let size = (1920., 1200.);
    let mut rt = AppSpec {
        on_key: Some(studio_key),
        ..AppSpec::without_init("Studio", size, view)
    }
    .with_state(studio)
    .on_key_capture(studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    assert!(rt.find("arrangement").is_some());
    #[cfg(feature = "workspace-experimental")]
    assert!(rt.find("wui-ct-compose-trigger").is_some());
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.settle_all();
    rt.frame(0.016);
}

fn press(rt: &mut Runtime<Studio>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    eprintln!("{key} pointer=({x:.1}, {y:.1})");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    settle(rt);
}

fn undo(rt: &mut Runtime<Studio>, label: &str) {
    let event = KeyEvent::from(Key::Command('z'));
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_label(), Some(label));
}

#[test]
fn r10_pan_axis_and_single_history_in_both_mixers() -> anyhow::Result<()> {
    for docked in [false, true] {
        for (dx, dy, expected) in [(25., 0., 0.), (0., -25., 0.25), (0., 25., -0.25)] {
            let mut rt = mounted()?;
            rt.update(|s, _| {
                if docked {
                    s.layout.bottom_tab = crate::layout::BottomTab::Mixer;
                    s.layout.bottom_height_mixer = 520.;
                    s.layout.bottom_open = true;
                } else {
                    s.layout.bottom_open = false;
                    s.switch(crate::Page::Mixer);
                }
            });
            settle(&mut rt);
            let before = rt.state.song.doc().clone();
            let id = before.tracks()[0].id();
            assert_eq!(before.tracks()[0].pan(), 0.);
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let (x, y) = rt.find(&format!("mix-pan-{id}")).expect("pan knob");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(x + dx, y + dy);
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.pointer_up(x + dx, y + dy);
            settle(&mut rt);
            let pan = rt.state.song.doc().tracks()[0].pan();
            eprintln!("docked={docked}, dx={dx}, dy={dy}, committed pan={pan}");
            assert_eq!(pan, expected);
            let history = rt.state.song.ctl.undo_stack();
            if dy == 0. {
                assert_eq!(history.undo_len(), depth);
            } else {
                assert_eq!(history.undo_len(), depth + 1);
                assert_eq!(history.undo_label(), Some("Track Pan"));
                assert!(rt.state.song.ctl.undo()?);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            }
        }
    }
    Ok(())
}

#[test]
fn transport_signs_change_bpm_only_and_undo_one_edit_each() -> anyhow::Result<()> {
    let mut rt = mounted()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert_eq!(original.tempo().get(), 120.);
    for (key, bpm) in [("tempo-up", 121.), ("tempo-down", 119.)] {
        press(&mut rt, key);
        let doc = rt.state.song.doc();
        let history = rt.state.song.ctl.undo_stack();
        eprintln!(
            "{key}: BPM={} tracks={} depth={} undo={:?}",
            doc.tempo().get(),
            doc.tracks().len(),
            history.undo_len(),
            history.undo_label()
        );
        assert_eq!(doc.tempo().get(), bpm, "{key}: {}", rt.state.notice);
        assert_eq!(doc.tracks().len(), original.tracks().len());
        assert_eq!(history.undo_len(), depth + 1);
        assert_eq!(history.undo_label(), Some("Change Tempo"));
        let readout = format!("{bpm:.1} BPM    /    4/4");
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("tempo-readout") && e.text.as_deref() == Some(readout.as_str())
        }));
        undo(&mut rt, "Change Tempo");
        assert!(Arc::ptr_eq(rt.state.song.doc(), &original));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    Ok(())
}

#[test]
fn transport_signs_share_tempo_slider_and_hover_help() -> anyhow::Result<()> {
    let mut rt = mounted()?;
    let tree = rt.accessibility_tree();
    let (_, slider) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some("tempo"))
        .expect("accessible tempo slider");
    assert_eq!(slider.role(), Role::Slider);
    assert_eq!(slider.label(), Some("Tempo in BPM"));
    assert_eq!(slider.numeric_value(), Some(120.));
    eprintln!("BPM readout={:?}", rt.presented("tempo-readout"));
    for (key, glyph) in [("tempo-down", "−"), ("tempo-up", "+")] {
        let elements = rt.elements();
        let sign = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(sign.role, "presentation");
        assert_eq!(sign.label.as_deref(), Some(glyph));
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.2);
        rt.frame(0.7);
        let tip = rt.help_tooltip().map(|(text, _)| text);
        eprintln!(
            "{key}: {:?} {} {glyph} tooltip={tip:?}",
            sign.rect, sign.role
        );
        assert_eq!(tip, Some("Enter to type a tempo; arrows adjust by one BPM"));
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compose_create_audio_adds_one_track_without_changing_bpm() -> anyhow::Result<()> {
    let mut rt = mounted()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let trigger = "wui-ct-compose-trigger";
    let elements = rt.elements();
    let button = elements
        .iter()
        .find(|e| e.key.as_deref() == Some(trigger))
        .unwrap();
    assert_eq!(button.role, "button");
    assert_eq!(button.label.as_deref(), Some("Create track"));
    press(&mut rt, trigger);
    assert!(Arc::ptr_eq(rt.state.song.doc(), &original));
    let audio = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "option" && e.label.as_deref() == Some("create Audio track"))
        .expect("Audio option in the live Create track chooser");
    press(&mut rt, audio.key.as_deref().unwrap());
    let doc = rt.state.song.doc();
    assert_eq!(doc.tracks().len(), original.tracks().len() + 1);
    assert_eq!(doc.tempo(), original.tempo());
    let history = rt.state.song.ctl.undo_stack();
    assert_eq!(history.undo_len(), depth + 1);
    assert_eq!(history.undo_label(), Some("Add Track"));
    undo(&mut rt, "Add Track");
    assert!(Arc::ptr_eq(rt.state.song.doc(), &original));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}
