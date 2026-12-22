//! R10: distinguish the Browser's text-entry scope from a missing palette binding.
use crate::{Controller, Score, Studio, browser};
use rune::{AppSpec, Env, Key, KeyEvent, Mods, Runtime};

fn primary(c: char) -> KeyEvent {
    // Rune reports the platform key alongside the primary shortcut flag.
    let mods = if cfg!(target_os = "macos") {
        Mods::CMD | Mods::LOGO
    } else {
        Mods::CMD | Mods::CTRL
    };
    KeyEvent {
        key: Key::Command(c),
        mods,
    }
}

fn press(rt: &mut Runtime<Studio>, event: KeyEvent) {
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    rt.settle_all();
}

#[test]
fn ctrl_k_stays_out_of_browser_search_then_opens_after_escape() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Focus.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.paths.local = dir.path().to_owned();
    s.browser = browser::State::new(dir.path());
    let size = (1600., 920.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(s)
    .window_key("studio-main")
    .on_key_capture(crate::studio_key_capture)
    .on_key_up_capture(|s, ev, tx| {
        crate::forge::keybed::physical_up(s, ev, tx) || crate::typing::up(s, ev, tx)
    })
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();

    // Opening the dock itself requests focus; don't inject a focus flag.
    press(&mut rt, primary('7'));
    assert_eq!(rt.presented_focus_key(), Some("browser-search"));
    press(&mut rt, Key::Text("lead".into()).into());
    assert_eq!(browser::search_edit(&rt.state).text, "lead");
    rt.update(|_, tx| assert!(tx.text_focused() && tx.focus_within("browser-search")));

    let chord = primary('k');
    press(&mut rt, chord.clone());
    assert!(!rt.state.commands.is_open());
    assert!(rt.find("command-search").is_none());
    assert_eq!(rt.presented_focus_key(), Some("browser-search"));
    assert_eq!(browser::search_edit(&rt.state).text, "lead");

    // Same window, same dock and query, same chord. Only focus changes.
    press(&mut rt, Key::Escape.into());
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    rt.update(|_, tx| assert!(!tx.text_focused()));
    assert!(rt.find("browser-search").is_some());
    assert!(!rt.state.commands.is_open());
    press(&mut rt, chord);
    assert!(rt.state.commands.is_open());
    assert_eq!(rt.presented_focus_key(), Some("command-search"));
    assert_eq!(browser::search_edit(&rt.state).text, "lead");
    Ok(())
}
