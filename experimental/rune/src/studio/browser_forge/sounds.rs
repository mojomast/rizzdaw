//! Arrangement's compact Sounds panel, mounted as a child of `browser`.
//! These are bounded factory previews, not held notes on a track monitor.

use super::{Palette, PreviewStatus, Studio, clear_preview, stop_preview};
use crate::browser_forge::note_name;
use rizz_vm::forge::keybed::{KEYBED_MINIMUM_WIDTH, keybed_frame};
use rune::{Color, El, el};

const BASS: [&str; 3] = ["Ballast", "Intake", "Live Wire"];
const C2: u8 = 36;

fn add(s: &mut Studio, name: &'static str, tx: &mut rune::Tx) {
    if s.record.active() || s.automation.active() || crate::forge::pending(s) {
        s.notice = "Finish the current take or draft before adding an instrument".into();
        return;
    }
    stop(s);
    let mut added = None;
    s.run(|ctl| {
        added = Some(ctl.add_live_forge_track(name)?);
        Ok(())
    });
    if let Some(index) =
        added.and_then(|id| s.song.doc().tracks().iter().position(|t| t.id() == id))
    {
        s.select_track(index);
        s.reveal_track();
        tx.focus_when_shown("sounds-perform", true);
        s.notice = format!("Added {name} · play A W S E D F T G Y H U J K");
    }
}

fn play(s: &mut Studio, preset: &'static str, pitch: u8) {
    // Clear the previous row's ownership and seek position. This also lets
    // an identical key retrigger from the cache after Stop or output loss.
    clear_preview(s);
    s.browser.selected_forge = Some(preset);
    let allowed = crate::preview_allowed(s);
    s.browser
        .preview
        .select_forge_preset(preset, s.song.doc().tempo().get(), pitch, allowed);
    // Even a silent render initially requests playback. Only Studio's
    // normal commit_preview after transport telemetry can authorize a start.
    if !allowed {
        stop_preview(s);
    }
}

/// Close only this surface's audition. A regular Browser selection owns a row.
pub(crate) fn stop(s: &mut Studio) {
    if s.browser.selected_path.is_none() && s.browser.selected_forge.is_some() {
        stop_preview(s);
    }
}

/// Width and height are host points. Reserve at least 240 × 144 at scale 1.
pub(crate) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let inner = w - 16. * u;
    let preview = &s.browser.preview;
    let selected = s
        .browser
        .selected_forge
        .filter(|name| s.browser.selected_path.is_none() && BASS.contains(name));
    let preset = selected.unwrap_or(BASS[0]);
    let active = selected.is_some() && (preview.is_playing() || preview.playback_pending());
    // The preview cache key ends in the requested MIDI pitch. Read it for
    // display only; the keyboard always sends the VM frame's own pitch.
    let pitch = selected.and_then(|_| {
        preview
            .selected_path()?
            .file_name()?
            .to_str()?
            .parse::<u8>()
            .ok()
    });
    let status = match (selected, preview.status()) {
        (None, _) => "Choose a bass or play a key".into(),
        (_, PreviewStatus::Failed(error)) => error.clone(),
        (_, PreviewStatus::Loading(_)) => format!("Rendering {preset}…"),
        _ => {
            let state = if let Some(error) = preview.playback_error() {
                error
            } else if !crate::preview_allowed(s) {
                "Output off"
            } else if preview.is_playing() {
                if preview.looping() {
                    "Looping"
                } else {
                    "Playing"
                }
            } else if active {
                "Starting…"
            } else {
                "Ready"
            };
            format!(
                "{state} · {preset} · {}",
                pitch.map(note_name).unwrap_or_default()
            )
        }
    };
    let mut panel = el()
        .key("sounds")
        .role("group")
        .label("Sounds · Forge bass")
        .size(w, h)
        .fill(p.panel)
        .child(
            p.label("Sounds · Forge bass", 13., 650., p.ink)
                .absolute(8. * u, 10. * u),
        )
        .child(
            p.control("sounds-stop", "Stop", 50., active, stop)
                .h(24. * u)
                .absolute(w - 58. * u, 5. * u),
        )
        .child(
            p.label(&status, 11., 540., p.dim)
                .key("sounds-status")
                .help(status)
                .max_lines(1)
                .truncate()
                .size(inner, 16. * u)
                .absolute(8. * u, h - 20. * u),
        );
    if w >= 360. * u {
        panel = panel.child(
            p.control("sounds-add", "Add to Song", 106., false, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| add(s, preset, tx))
                .label(format!("Add {preset} as a playable Forge track"))
                .press_on_return()
                .absolute(w - 170. * u, 5. * u),
        );
    }
    if w >= 530. * u
        && s.song.doc().tracks().get(s.track).is_some_and(|track| {
            rizzdaw_rune::controller::forge::live_midi(track)
                && track.native_instrument().is_some_and(|slot| slot.enabled)
                && !rizz_engine::freeze::is_frozen(track)
        })
    {
        let track = &s.song.doc().tracks()[s.track];
        panel = panel.child(
            p.control("sounds-perform", "Play track · A–K", 142., false, |_| {})
                .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                    stop(s);
                    tx.focus("sounds-perform", true);
                    s.notice = "Typing plays the selected track · move focus to release".into();
                })
                .label(format!(
                    "Play {} with computer keys A through K",
                    track.name()
                ))
                .press_on_return()
                .absolute(w - 320. * u, 5. * u),
        );
    }
    let step = (inner / u + 4.) / 3.;
    for (index, name) in BASS.into_iter().enumerate() {
        panel = panel.child(
            p.control(
                &format!("sounds-bass-{index}"),
                name,
                step - 4.,
                name == preset,
                move |s| play(s, name, C2),
            )
            .help(format!("Preview {name} at C2"))
            .absolute((8. + index as f32 * step) * u, 34. * u),
        );
    }

    // Use the shared one-octave geometry even in a wide panel. Render black
    // keys last so they own the overlapping hit targets just as in Forge.
    let Ok(frame) = keybed_frame(KEYBED_MINIMUM_WIDTH, 300., 2) else {
        return panel;
    };
    let sx = inner / frame.keyboard_bounds.width;
    let sy = (h - 90. * u) / frame.keyboard_bounds.height;
    for key in frame.white_keys.iter().chain(&frame.black_keys) {
        let note = key.key;
        let name = note_name(note);
        let b = key.bounds;
        let height = b.height * sy;
        let fill = if active && pitch == Some(note) {
            p.accent
        } else if key.black {
            Color::BLACK.mix(p.panel, 0.25)
        } else {
            Color::WHITE.mix(p.panel, 0.12)
        };
        let mut cell = el()
            .key(format!("sounds-key-{note}"))
            .role("button")
            .label(format!("Preview {preset} {name}"))
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .size(b.width * sx - u, height)
            .radius(3. * u)
            .fill(fill)
            .hover_fill(fill.mix(p.accent, 0.4))
            .absolute(8. * u + b.x * sx, 66. * u)
            .on_press(move |s: &mut Studio, _: &mut rune::Tx| play(s, preset, note));
        if !key.black {
            cell = cell.child(
                p.label(name, 11., 600., Color::BLACK)
                    .absolute(5. * u, height - 17. * u),
            );
        }
        panel = panel.child(cell);
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};
    use std::time::{Duration, Instant};

    #[test]
    fn blank_arrangement_renders_a_bass_key_without_history_or_output() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Sounds.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser = crate::browser::State::new(dir.path());
        s.page = crate::Page::Arrange;
        s.track = usize::MAX; // No usable target even though the blank template has an audio lane.
        let before = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                view(s, &Palette::new(s.style, 1280., 720., 1.), 240., 144.)
            },
            (240., 144.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        for note in 36..=48 {
            assert!(rt.find(&format!("sounds-key-{note}")).is_some());
        }
        rt.click("sounds-bass-1");
        rt.frame(0.016);
        rt.click("sounds-key-37");
        let s = &mut rt.state;
        assert_eq!(s.browser.selected_forge, Some("Intake"));
        let preview = &mut s.browser.preview;
        assert!(!preview.playback_pending());
        let deadline = Instant::now() + Duration::from_secs(15);
        while preview.is_busy() {
            assert!(Instant::now() < deadline, "Forge preview timed out");
            preview.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = preview.current().expect("real factory render");
        assert!(data.key.path.ends_with("37"));
        assert!(data.audio.channel(0).iter().any(|x| x.abs() > 0.001));
        assert!(!preview.is_playing() && !preview.playback_pending());
        // Simulate an allowed gesture without ever committing to a device.
        // Replaying the cached key must arm it; Stop must revoke that intent.
        s.null = false;
        s.null_explicit = false;
        play(s, "Intake", 37);
        assert!(s.browser.preview.playback_pending());
        stop(s);
        assert!(!s.browser.preview.playback_pending());
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.song.ctl.document_revision(), revision);
        assert!(!s.song.ctl.undo_stack().is_dirty());
        Ok(())
    }
}
