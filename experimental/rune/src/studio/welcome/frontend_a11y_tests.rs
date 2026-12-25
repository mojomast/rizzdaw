//! FRONTEND next-topic queue (issue #162): Welcome accessibility and
//! compact-layout contract tests. Items 1–3 of the batch: compact New/Open
//! visibility and reachability, long Unicode recent names, missing recent
//! paths. Geometry assertions are exact; positions are measured, never
//! assumed.

use super::{State, Studio, tests::isolated_case};
use crate::{Controller, Score};
use anyhow::Result;
use rune::{Env, Runtime};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn settle(rt: &mut Runtime<Studio>) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        rt.frame(0.016);
        if rt.state.welcome.as_ref().is_none_or(State::idle) {
            rt.frame(0.016);
            return Ok(());
        }
        anyhow::ensure!(Instant::now() < until, "Welcome never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn blank_studio(seed: &Path) -> Result<Studio> {
    let mut s = Studio::new(Score::load(seed, true)?);
    s.layout = Default::default();
    s.welcome = Some(State::default());
    Ok(s)
}

fn runtime(s: Studio, size: (f32, f32)) -> Runtime<Studio> {
    let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt
}

fn element(rt: &Runtime<Studio>, key: &str) -> anyhow::Result<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .ok_or_else(|| anyhow::anyhow!("missing element {key}"))
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if x > 0.5 && y > 0.5 { x * y } else { 0. }
}

// Item 1 — Welcome compact layout: New/Open visible and reachable.
#[test]
fn compact_new_open_visible_and_reachable() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::compact_new_open_visible_and_reachable",
        run,
    )
}

fn run(root: &Path) -> Result<()> {
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    for size in [(1280., 800.), (480., 400.), (360., 320.)] {
        let mut rt = runtime(blank_studio(&seed)?, size);
        settle(&mut rt)?;
        anyhow::ensure!(
            rt.find("welcome-recovery").is_none(),
            "no recovery modal in a clean scan at {size:?}"
        );
        for key in ["welcome-template-0", "welcome-open", "welcome-enter"] {
            let e = element(&rt, key)?;
            anyhow::ensure!(
                e.rect[2] > 0. && e.rect[3] > 0.,
                "{key} zero-sized at {size:?}"
            );
            anyhow::ensure!(
                e.rect[0] >= -0.5 && e.rect[0] + e.rect[2] <= size.0 + 0.5,
                "{key} horizontally outside viewport at {size:?}: {:?}",
                e.rect
            );
            anyhow::ensure!(e.focusable, "{key} not focusable at {size:?}");
        }
        // New/Open vertically: inside the viewport or revealable by scrolling
        // the columns region — never clipped away without a scroll path.
        for key in ["welcome-template-0", "welcome-open"] {
            let rect = element(&rt, key)?.rect;
            if rect[1] >= 0. && rect[1] + rect[3] <= size.1 + 0.5 {
                continue;
            }
            let mut revealed = false;
            for step in 0..80 {
                rt.wheel_event(rune::WheelEvent::new(0., -4.).at(size.0 / 2., 200.));
                rt.frame(0.016 + step as f64 * 0.016);
            }
            rt.settle_all();
            rt.frame(0.016);
            let now = element(&rt, key)?.rect;
            if now[1] >= 0. && now[1] + now[3] <= size.1 + 0.5 {
                revealed = true;
            }
            anyhow::ensure!(
                revealed,
                "{key} neither visible nor scroll-revealable at {size:?}: {now:?}"
            );
        }
        // No two fixed-chrome interactive elements may overlap each other at
        // any size. Scroll-region children are excluded on purpose: their
        // element rects are unclipped layout positions, and the viewport
        // clips them — cross pairs would be false positives. Fixed chrome
        // never clips, so any overlap here is a real collision.
        const CHROME: [&str; 5] = [
            "welcome-enter",
            "welcome-find-recovery",
            "welcome-startup-next",
            "welcome-audio-settings",
            "welcome-examples",
        ];
        let focusables: Vec<_> = rt
            .elements()
            .iter()
            .filter(|e| {
                e.focusable && !e.disabled && e.key.as_deref().is_some_and(|k| CHROME.contains(&k))
            })
            .map(|e| (e.key.clone().unwrap_or_default(), e.rect))
            .collect();
        for (i, (ka, ra)) in focusables.iter().enumerate() {
            for (kb, rb) in &focusables[i + 1..] {
                let area = overlap(*ra, *rb);
                anyhow::ensure!(
                    area <= 1.0,
                    "interactive overlap at {size:?}: {ka} vs {kb} area {area}: {ra:?} {rb:?}"
                );
            }
        }
        // Keyboard reachability: Tab traversal must land on both New and Open.
        let mut seen = Vec::new();
        for _ in 0..60 {
            let event = rune::KeyEvent::from(rune::Key::Tab);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            if let Some(key) = rt.presented_focus_key() {
                if seen.last() != Some(&key.to_string()) {
                    seen.push(key.to_string());
                }
            }
        }
        for want in ["welcome-template-0", "welcome-open"] {
            anyhow::ensure!(
                seen.iter().any(|k| k == want),
                "{want} never reached by Tab at {size:?}: {seen:?}"
            );
        }
    }
    Ok(())
}

// Item 2 — long Unicode recent names sharing one prefix stay distinguishable
// and expose the exact full name.
#[test]
fn unicode_recent_names_distinguish_equal_prefixes() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::unicode_recent_names_distinguish_equal_prefixes",
        unicode_names,
    )
}

fn unicode_names(root: &Path) -> Result<()> {
    let prefix = "Mélodie-électronique-études-pour-piano-préparé--";
    let first = root.join(format!("{prefix}première-version.rizz"));
    let second = root.join(format!("{prefix}dernière-révision.rizz"));
    Controller::create(&first)?;
    Controller::create(&second)?;
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let mut s = blank_studio(&seed)?;
    s.layout.recents.record(&first);
    s.layout.recents.record(&second);
    let mut rt = runtime(s, (1280., 800.));
    settle(&mut rt)?;
    let rows: Vec<_> = (0..2)
        .map(|i| {
            element(&rt, &format!("welcome-recent-{i}"))
                .map(|e| (e.label.clone(), e.help.clone(), e.rect))
        })
        .collect::<Result<Vec<_>>>()?;
    let name0 = format!("{prefix}première-version");
    let name1 = format!("{prefix}dernière-révision");
    // Exact full identity — Unicode bytes intact — in every row's spoken label.
    for (i, (label, help, _)) in rows.iter().enumerate() {
        let want = if i == 0 { &name1 } else { &name0 }; // recents are newest-first
        anyhow::ensure!(
            label.as_deref().is_some_and(|l| l.contains(want)),
            "row {i} label misses the exact full name {want}: {label:?}"
        );
        anyhow::ensure!(
            help.as_deref().is_some_and(|h| h.contains(want)),
            "row {i} help misses the exact full name {want}: {help:?}"
        );
    }
    // The visible names must differ from each other and stay inside the row.
    let visible: Vec<_> = (0..2)
        .map(|i| {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some(&*format!("welcome-recent-name-{i}")))
                .map(|e| (e.text.clone(), e.rect))
        })
        .collect();
    let (text0, rect0) = visible[0].clone().unwrap();
    let (text1, _rect1) = visible[1].clone().unwrap();
    anyhow::ensure!(
        text0 != text1,
        "sibling rows render indistinguishable names"
    );
    // Geometry: the name text element never exceeds its row horizontally.
    let row_rect = rows[0].2;
    anyhow::ensure!(
        rect0[0] >= row_rect[0] - 0.5 && rect0[0] + rect0[2] <= row_rect[0] + row_rect[2] + 0.5,
        "name escapes its row horizontally: name {rect0:?} row {row_rect:?}"
    );
    Ok(())
}

// Item 3 — a missing recent path reads as a readable error and keeps the
// recovery action reachable.
#[test]
fn missing_recent_path_readable_error_reachable_recovery() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::missing_recent_path_readable_error_reachable_recovery",
        missing_recent,
    )
}

fn missing_recent(root: &Path) -> Result<()> {
    let gone = root.join("Gone Session.rizz");
    Controller::create(&gone)?;
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let mut s = blank_studio(&seed)?;
    s.layout.recents.record(&gone);
    std::fs::remove_file(&gone)?;
    let mut rt = runtime(s, (1280., 800.));
    settle(&mut rt)?;
    let row = element(&rt, "welcome-recent-0")?;
    let label = row.label.clone().unwrap_or_default();
    anyhow::ensure!(
        label.contains("missing"),
        "row label must read as missing: {label:?}"
    );
    // The visible location text reads Missing — not a bare path dump.
    let visible_missing = rt.elements().iter().any(|e| {
        e.text
            .as_deref()
            .is_some_and(|t| t.starts_with("Missing — "))
    });
    anyhow::ensure!(visible_missing, "no readable Missing — location text");
    // Recovery action: Find recovery must be mounted, focusable, enabled.
    let find = element(&rt, "welcome-find-recovery")?;
    anyhow::ensure!(find.focusable, "Find recovery not focusable");
    anyhow::ensure!(!find.disabled, "Find recovery disabled with a scan idle");
    // The missing row must not silently open nothing: activating it either
    // refuses with a readable notice or is disabled.
    let row_disabled = element(&rt, "welcome-recent-0")?.disabled;
    if !row_disabled {
        rt.click("welcome-recent-0");
        for _ in 0..10 {
            rt.frame(0.016);
        }
        let notice_visible = rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("welcome-notice")
                || e.text.as_deref().is_some_and(|t| {
                    t.contains("missing")
                        || t.contains("Missing")
                        || t.contains("not found")
                        || t.contains("unavailable")
                })
        }) || !rt.state.notice.is_empty();
        anyhow::ensure!(
            notice_visible,
            "clicking a missing recent produced no readable error: notice {:?}",
            rt.state.notice
        );
    }
    Ok(())
}

// Item 4 — keyboard-only traversal: the whole ring is reachable, cycling,
// and never dead-ends; every focused control shows visible keyboard focus.
#[test]
fn keyboard_ring_complete_no_dead_ends() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::keyboard_ring_complete_no_dead_ends",
        ring_audit,
    )
}

fn ring_audit(root: &Path) -> Result<()> {
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let recent = root.join("Ring Recent.rizz");
    Controller::create(&recent)?;
    for size in [(1280., 800.), (480., 400.)] {
        let mut s = blank_studio(&seed)?;
        s.layout.recents.record(&recent);
        let mut rt = runtime(s, size);
        settle(&mut rt)?;
        // Every focusable, enabled control mounted in the tree is part of the
        // contract — the ring must visit all of them, whoever they are.
        let mut expected: Vec<String> = rt
            .elements()
            .iter()
            .filter(|e| e.focusable && !e.disabled && e.key.is_some())
            .filter_map(|e| e.key.clone())
            .collect();
        expected.sort();
        expected.dedup();
        anyhow::ensure!(!expected.is_empty(), "no welcome focusables at {size:?}");
        // Walk two full passes: focus must move on every Tab, never strand
        // outside the ring, and the sequence must be a clean cycle.
        rt.update(|_, tx| tx.focus("welcome-enter", true));
        rt.frame(0.016);
        let mut sequence: Vec<String> = Vec::new();
        let mut stuck = 0usize;
        for _ in 0..160 {
            let before = rt.presented_focus_key().map(str::to_owned);
            let event = rune::KeyEvent::from(rune::Key::Tab);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            let after = rt.presented_focus_key().map(str::to_owned);
            match (&before, &after) {
                (Some(b), Some(a)) if b == a => stuck += 1,
                _ => {}
            }
            if let Some(a) = after {
                sequence.push(a);
            }
        }
        anyhow::ensure!(
            stuck == 0,
            "Tab stuck on the same control {stuck} times at {size:?}"
        );
        let visited: std::collections::BTreeSet<_> = sequence.iter().cloned().collect();
        for want in &expected {
            anyhow::ensure!(
                visited.contains(want),
                "focusable {want} never reached by keyboard at {size:?}"
            );
        }
        // No focus stop may land outside the mounted focusable controls
        // (a dead end into hidden or inert chrome).
        let members: std::collections::BTreeSet<_> = expected.iter().cloned().collect();
        for stop in &sequence {
            anyhow::ensure!(
                members.contains(stop),
                "keyboard focus escaped to unmounted or inert {stop} at {size:?}"
            );
        }
        // Visible focus: the presented focus target reports focused +
        // focus-visible in the tree (the ring is painted, not just logical).
        rt.update(|_, tx| tx.focus("welcome-open", true));
        rt.frame(0.016);
        anyhow::ensure!(
            rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("welcome-open") && e.focused && e.focus_visible
            }),
            "welcome-open has no visible keyboard focus indication at {size:?}"
        );
    }
    Ok(())
}

// Item 5 — modal dismissal returns focus to the initiating control.
#[test]
fn modal_dismissal_returns_focus() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::modal_dismissal_returns_focus",
        modal_focus,
    )
}

fn genuine_checkpoint(project: &Path) -> Result<()> {
    // A real autosave checkpoint written by the actual Recovery worker — the
    // scan only offers these, never bare copies with invented names.
    use rizzdaw_rune::controller::recovery::Recovery;
    let mut ctl = Controller::open(project, true)?;
    ctl.set_tempo(131.)?;
    let mut recovery = Recovery::default();
    anyhow::ensure!(
        recovery.snapshot(&ctl)?,
        "snapshot must accept a dirty edit"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = recovery.tick(&ctl);
        let written = project
            .parent()
            .unwrap()
            .read_dir()?
            .flatten()
            .map(|e| e.path())
            .any(|p| {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                name.starts_with(&format!(
                    "{}.rune_",
                    project.file_name().unwrap().to_string_lossy()
                )) && name.ends_with(".rizz")
            });
        if written {
            return Ok(());
        }
        anyhow::ensure!(Instant::now() < deadline, "checkpoint never written");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn modal_focus(root: &Path) -> Result<()> {
    // The recovery modal is the welcome screen's modal surface. It is not
    // control-initiated (it appears when the scan finds checkpoints), so the
    // contract is the documented one: dismissal lands focus deliberately on
    // Enter Studio — never nowhere, never a control hidden under the modal.
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let crashed = root.join("Crashed.rizz");
    Controller::create(&crashed)?;
    genuine_checkpoint(&crashed)?;
    let mut s = blank_studio(&seed)?;
    s.layout.recents.record(&crashed);
    let mut rt = runtime(s, (1280., 800.));
    settle(&mut rt)?;
    anyhow::ensure!(
        rt.find("welcome-recovery").is_some(),
        "a crashed recent with a genuine checkpoint must surface the recovery modal"
    );
    {
        // Escape or Dismiss must land focus on a mounted, focusable welcome
        // control — per the documented design, Enter Studio.
        for key in [rune::Key::Escape] {
            let event = rune::KeyEvent::from(key);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
        }
        anyhow::ensure!(
            rt.find("welcome-recovery").is_none(),
            "Escape did not dismiss the recovery modal"
        );
        let focused = rt.presented_focus_key().map(str::to_owned);
        anyhow::ensure!(
            focused.as_deref() == Some("welcome-enter"),
            "recovery dismissal must land focus on welcome-enter, got {focused:?}"
        );
        anyhow::ensure!(
            rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("welcome-enter") && e.focused && e.focus_visible
            }),
            "the focus return target shows no visible keyboard focus"
        );
    }
    Ok(())
}
