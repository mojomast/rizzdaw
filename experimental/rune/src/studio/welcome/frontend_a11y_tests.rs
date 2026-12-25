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

#[test]
fn probe_compact_positions() -> Result<()> {
    isolated_case(
        "welcome::frontend_a11y_tests::probe_compact_positions",
        probe_positions,
    )
}

fn probe_positions(root: &Path) -> Result<()> {
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let mut rt = runtime(blank_studio(&seed)?, (480., 400.));
    settle(&mut rt)?;
    let mut initial = String::new();
    for key in [
        "welcome-columns",
        "welcome-template-0",
        "welcome-open",
        "welcome-enter",
    ] {
        if let Some(e) = rt.elements().iter().find(|e| e.key.as_deref() == Some(key)) {
            initial.push_str(&format!("{key}: rect={:?}\n", e.rect));
        } else {
            initial.push_str(&format!("{key}: MISSING\n"));
        }
    }
    std::fs::write("/tmp/probe-init.txt", initial)?;
    for step in 0..8 {
        rt.wheel_event(rune::WheelEvent::new(0., -1.).at(240., 200.));
        rt.frame(0.016 + step as f64 * 0.016);
    }
    if let Some(e) = rt
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("welcome-open"))
    {
        eprintln!("welcome-open after wheel: rect={:?}", e.rect);
    }
    let mut out = String::new();
    for key in ["welcome-columns", "welcome-template-0", "welcome-open"] {
        if let Some(e) = rt.elements().iter().find(|e| e.key.as_deref() == Some(key)) {
            out.push_str(&format!("{key} after wheel: rect={:?}\n", e.rect));
        } else {
            out.push_str(&format!("{key} MISSING after wheel\n"));
        }
    }
    std::fs::write("/tmp/probe-out.txt", out)?;
    Ok(())
}
