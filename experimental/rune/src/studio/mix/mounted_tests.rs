//! Exercise the actual Studio mounts, including the enclosing scroll and key owners.
use super::*;
use rune::{AppSpec, Cursor, ElementInfo, Env, KeyEvent, Mods, PhysicalInput, Runtime, WheelEvent};

fn headless(size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&path, true)?);
    studio.ui_zoom = 1.;
    #[cfg(feature = "workspace-experimental")]
    crate::workspace::open(&mut studio);
    let rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(studio)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    Ok(rt)
}

fn arrange(size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = headless(size)?;
    rt.frame(0.);
    Ok(rt)
}

fn mounted(bottom_height: Option<f32>) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = arrange((1920., 1200.))?;
    rt.update(|s, _| {
        s.layout.bottom_open = bottom_height.is_some();
        if let Some(height) = bottom_height {
            s.layout.bottom_tab = crate::layout::BottomTab::Mixer;
            s.layout.bottom_height_mixer = height;
        } else {
            s.switch(crate::Page::Mixer);
        }
    });
    rt.settle_all();
    rt.frame(0.016);
    assert_eq!(rt.find("arrangement").is_some(), bottom_height.is_some());
    Ok(rt)
}

fn element(rt: &Runtime<Studio>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_six_channels_fill_the_bank_and_open_the_pressed_insert() -> anyhow::Result<()> {
    for (size, min_pitch, master_width) in
        [((1024., 576.), 140., 138.), ((1440., 900.), 204., 172.)]
    {
        let mut rt = headless(size)?;
        rt.poll = None;
        rt.state.song.ctl.add_track("Lead")?;
        rt.state.song.ctl.add_track("Double")?;
        rt.frame(0.);
        rt.update(|s, _| s.switch(crate::Page::Mixer));
        rt.settle_all();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let master = element(&rt, "mix-strip-master").rect;
        let output = element(&rt, "mix-volume-master").rect;
        let [start, _, room, _] = element(&rt, "mix-channel-scroll").rect;
        assert_eq!(master[2], master_width);
        assert_eq!(master[0], start + room + 12.);
        assert_eq!(before.tracks().len(), 6);
        let mut edge = start;
        for tr in before.tracks() {
            let id = tr.id();
            let [x, _, w, _] = element(&rt, &format!("mix-strip-{id}")).rect;
            assert_eq!(x, edge);
            assert!(w >= min_pitch);
            edge += w;
            let rail = element(&rt, &format!("mix-volume-{id}")).rect;
            assert_eq!((rail[1], rail[3]), (output[1], output[3]));
            let fx = element(&rt, &format!("mix-fx-{id}"));
            let tag = element(&rt, &format!("mix-channel-tag-{id}")).rect;
            let name = element(&rt, &format!("mix-channel-name-{id}")).rect;
            assert!(!fx.focusable && fx.rect[0] >= tag[0] + tag[2]);
            assert!(fx.rect[1] + fx.rect[3] <= name[1]);
        }
        assert!((0.0..6.0).contains(&(start + room - edge)));
        let id = before.tracks()[5].id();
        rt.click(&format!("mix-fx-{id}"));
        rt.frame(0.016);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
        assert_eq!(
            element(&rt, "mix-insert-title").text.as_deref(),
            Some("Insert · Double")
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("mix-insert-filter");
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().track(id).unwrap().devices().len(), 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        if size.0 == 1440. {
            rt.click("mix-detail-toggle");
            rt.frame(0.016);
            let card = element(&rt, "mix-detail-strip").rect;
            let last = element(&rt, &format!("mix-strip-{id}")).rect;
            assert!(last[0] + last[2] <= card[0] && card[0] + card[2] <= master[0]);
            assert_eq!(element(&rt, "mix-strip-master").rect, master);
        }
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_null_bank_paints_focus_only_on_the_active_descendant() -> anyhow::Result<()> {
    use rune::render::cpu_boot::{CpuPainter, Scene, Target as CpuTarget, attach_text};

    // Focus metadata alone misses inherited rings. Paint the same settled
    // layout with and without keyboard focus, entirely in memory at scale 1.
    fn pixels(rt: &mut Runtime<Studio>) -> anyhow::Result<Vec<u8>> {
        rt.settle_all();
        rt.frame(0.016);
        let (w, h) = rt.viewport();
        let (w, h) = (w as u32, h as u32);
        let mut buffer = vec![0; (w * h * 4) as usize];
        let mut painter = CpuPainter::new(1);
        let clear = rt.clear_color();
        let smoothing = rt.font_smoothing();
        let stops = rt.fade_stops();
        let paint = rt.paint_buffers_mut();
        painter.fill_masks(paint.atlas);
        let scene = Scene::new(paint.instances, paint.atlas, paint.images, (w, h), clear)
            .font_smoothing(smoothing)
            .fade_stops(stops)
            .degraded(true);
        painter
            .paint(&scene, &mut CpuTarget::new(&mut buffer, w, h))
            .map_err(|e| anyhow::anyhow!("CPU paint failed: {e:?}"))?;
        Ok(buffer)
    }

    for size in [(1024., 576.), (1440., 900.)] {
        let mut rt = headless(size)?;
        assert!(rt.state.null);
        rt.poll = None;
        rt.set_renderer_kind(rune::RendererKind::Cpu);
        rt.set_srgb_blend(true);
        rt.set_outline_gliding(false);
        attach_text(rt.paint_buffers_mut().atlas);
        rt.frame(0.);
        rt.update(|s, _| s.switch(crate::Page::Mixer));
        let doc = rt.state.song.doc().clone();
        let id = doc.tracks()[rt.state.track].id();
        for (key, expected) in [
            (None, format!("mix-select-{id}")),
            (Some(Key::Down), format!("mix-pan-{id}")),
            (Some(Key::End), "mix-volume-master".into()),
        ] {
            if let Some(key) = key {
                rt.update(|_, tx| tx.focus("mix-bank", true));
                rt.frame(0.);
                press(&mut rt, key);
            }
            let focused = pixels(&mut rt)?;
            let bank = element(&rt, "mix-bank");
            assert!(bank.focused && bank.focus_visible);
            assert_eq!(
                super::tests::bank_active_descendant(&rt).as_deref(),
                Some(expected.as_str())
            );
            let active = element(&rt, &expected);
            assert!(active.item_selected && !active.focusable);
            let [left, top, width, height] = active.rect;
            let [x, y, w, h] = element(&rt, "mix-panel").rect;
            rt.update(|_, tx| tx.blur());
            let blurred = pixels(&mut rt)?;
            assert!(!element(&rt, "mix-bank").focused);
            let mut changed = 0;
            for py in y as usize..(y + h) as usize {
                for px in x as usize..(x + w) as usize {
                    let i = (py * size.0 as usize + px) * 4;
                    if focused[i..i + 4] == blurred[i..i + 4] {
                        continue;
                    }
                    // Two-point ring, one-point gap and a pixel for antialiasing.
                    assert!(
                        (left - 4.0..=left + width + 4.0).contains(&(px as f32))
                            && (top - 4.0..=top + height + 4.0).contains(&(py as f32)),
                        "{size:?}: stray focus paint at {px},{py} with {expected} active"
                    );
                    changed += 1;
                }
            }
            assert!(changed > 0, "{expected} has no visible focus ring");
        }
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_null_ctrl_2_focuses_compact_dock_then_page_with_keyboard_hints() -> anyhow::Result<()> {
    for size in [(1024., 576.), (1440., 900.)] {
        let mut rt = arrange(size)?;
        rt.update(|s, _| s.layout.bottom_height_mixer = 220.);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        assert!(rt.find("mix-bank").is_none());
        for page in [crate::Page::Arrange, crate::Page::Mixer] {
            press(&mut rt, Key::Command('2'));
            rt.settle_all();
            rt.frame(0.016);
            assert!(rt.state.page == page);
            assert_eq!(
                rt.find("arrangement").is_some(),
                page == crate::Page::Arrange
            );
            assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
            let bank = element(&rt, "mix-bank");
            assert!(bank.focused && bank.focus_visible);
            let keys = element(&rt, "mix-track-keys");
            let hint = element(&rt, "mix-track-hint");
            let guidance = format!("{} {}", keys.text.unwrap(), hint.text.unwrap());
            for token in ["Shift", "←/→", "↑/↓", "Enter: select"] {
                assert!(guidance.contains(token), "{guidance}");
            }
            let output = element(&rt, "mix-master-output");
            assert!(output.text.unwrap().ends_with("Output off"));
            let [x, y, w, h] = output.rect;
            let master = element(&rt, "mix-strip-master").rect;
            assert!(x + w <= master[0] + master[2]);
            assert!(y + h <= element(&rt, "mix-master-ceiling").rect[1]);
            let route = element(&rt, "mix-route-open").rect;
            let insert = element(&rt, "mix-add-insert").rect;
            for [x, y, w, h] in [keys.rect, hint.rect] {
                assert!(x >= route[0] + route[2] + 8.);
                assert!(x + w + 8. <= insert[0]);
                assert!(y + h <= bank.rect[1]);
            }
            let next = rt.state.track + 1;
            press(&mut rt, Key::Right);
            assert_eq!(rt.state.track, next);
            let id = before.tracks()[next].id();
            assert!(element(&rt, &format!("mix-select-{id}")).item_selected);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
            if page == crate::Page::Mixer {
                for (key, action) in [
                    (Key::Down, "pan"),
                    (Key::Down, "mute"),
                    (Key::Right, "solo"),
                ] {
                    press(&mut rt, key);
                    let hint = element(&rt, "mix-track-hint").text.unwrap();
                    assert!(hint.contains("Enter") && hint.contains(action), "{hint}");
                    assert!(element(&rt, &format!("mix-{action}-{id}")).item_selected);
                }
            }
        }
        press(&mut rt, Key::Text("i".into()));
        assert!(element(&rt, "mix-insert-gain_pan").focused);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(depth, rt.state.song.ctl.undo_stack().undo_len());
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_mounted_fader_drag_tracks_travel_and_keeps_master_pinned() -> anyhow::Result<()> {
    for size in [(1024., 576.), (1440., 900.)] {
        let mut rt = mounted(None)?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.state.song.ctl.set_volume(id, -6.)?;
        rt.set_viewport(size, 1.);
        rt.settle_all();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let key = format!("mix-volume-{id}");
        let [left, top, width, travel] = element(&rt, &key).rect;
        let master = element(&rt, "mix-strip-master").rect;
        let output = element(&rt, "mix-volume-master").rect;
        assert!(
            travel >= if size.0 == 1024. { 126. } else { 330. },
            "{size:?}: {travel} pt"
        );
        assert_eq!((top, travel), (output[1], output[3]));
        let x = left + width * 0.5;
        let y = fader_y(-6., top, travel);
        // The same fraction of either mounted rail must give the same gain.
        let end = y + travel * 0.20343;
        rt.pointer_down(x, y);
        rt.pointer_move(x, end);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        let preview = input_control(&rt.state, Target::Volume(Some(id))).value();
        assert!((preview + 17.77).abs() < 0.005, "{size:?}: {preview}");
        rt.pointer_up(x, end);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().track(id).unwrap().volume_db().get(),
            preview
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(element(&rt, "mix-strip-master").rect, master);
        assert_eq!(element(&rt, "mix-volume-master").rect, output);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compact_gain_and_peak_stay_independent_as_meter_data_changes() -> anyhow::Result<()> {
    let mut rt = headless((1024., 576.))?;
    rt.poll = None;
    rt.frame(0.);
    rt.update(|s, _| s.switch(crate::Page::Mixer));
    rt.settle_all();
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let id = before.tracks()[0].id();
    let gain = format!("mix-readout-volume-{id}");
    let peak = format!("mix-peak-{id}");
    let value = format!("mix-peak-value-{id}");
    let status = format!("mix-peak-status-{id}");
    let gain_rect = element(&rt, &gain).rect;
    let peak_rect = element(&rt, &peak).rect;
    assert_eq!(gain_rect[1], peak_rect[1]);
    assert!(gain_rect[0] + gain_rect[2] + 4. <= peak_rect[0]);
    assert!(gain_rect[3] >= 24. && peak_rect[3] >= 24.);
    let rail = element(&rt, "mix-volume-master").rect;
    assert!(rail[1] + rail[3] + 13. <= gain_rect[1]);
    for (serial, right, expected) in [(1, 1.25, "+1.9"), (2, f32::NAN, "—"), (3, 0., "+1.9")] {
        rt.update(|s, _| {
            let mut frame = Telemetry {
                meter_serial: serial,
                ..Telemetry::default()
            };
            frame.tracks.insert(
                id,
                MeterFrame {
                    target: MeterTarget::Track(id),
                    peak_l: 0.,
                    peak_r: right,
                    rms_l: 0.,
                    rms_r: 0.,
                },
            );
            s.frame = Some(frame);
        });
        rt.frame(0.016);
        assert_eq!(element(&rt, &value).text.as_deref(), Some(expected));
        assert_eq!(element(&rt, &gain).rect, gain_rect);
        assert_eq!(element(&rt, &peak).rect, peak_rect);
        assert_eq!(element(&rt, "mix-volume-master").rect, rail);
    }
    assert_eq!(element(&rt, &status).text.as_deref(), Some("CLIP R"));
    rt.click(&peak);
    rt.frame(0.016);
    assert_eq!(element(&rt, &value).text.as_deref(), Some("≤−60"));
    assert!(rt.state.mix.entry.is_none());
    rt.click(&gain);
    rt.frame(0.016);
    assert!(element(&rt, &entry_key(Target::Volume(Some(id)))).focused);
    press(&mut rt, Key::Escape);
    assert!(element(&rt, "mix-bank").focused);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_null_palette_enters_mixer_and_preserves_text_and_popup_focus() -> anyhow::Result<()> {
    let mut rt = arrange((1280., 720.))?;
    press(&mut rt, Key::Command('k'));
    assert!(element(&rt, "command-search").focused);
    press(&mut rt, Key::Text("ctrl+2".into()));
    press(&mut rt, Key::Enter);
    assert!(rt.state.page == crate::Page::Mixer);
    let bank = element(&rt, "mix-bank");
    assert!(bank.focused && bank.focus_visible);
    let before = rt.state.song.doc().clone();
    press(&mut rt, Key::Text("r".into()));
    rt.settle_all();
    assert!(element(&rt, "mix-route-reverb").focused);
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    let id = before.tracks()[rt.state.track].id();
    let field = entry_key(Target::Pan(id));
    assert!(element(&rt, &field).focused);
    for ch in ["2", "5", "R"] {
        press(&mut rt, Key::Text(ch.into()));
    }
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25R");
    assert!(element(&rt, &field).focused && rt.state.mix.popup.is_none());
    press(&mut rt, Key::Escape);
    let bank = element(&rt, "mix-bank");
    assert!(bank.focused && bank.focus_visible);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_null_mixer_mount_leaves_existing_keyboard_owners_alone() -> anyhow::Result<()> {
    for owner in ["tempo-entry", "command-search"] {
        let mut rt = arrange((1280., 720.))?;
        if owner == "tempo-entry" {
            rt.click("tempo-readout");
            rt.frame(0.016);
        } else {
            press(&mut rt, Key::Command('k'));
        }
        assert_eq!(rt.presented_focus_key(), Some(owner));
        // Simulate a layout change beneath an existing field or modal.
        rt.update(|s, _| s.switch(crate::Page::Mixer));
        rt.settle_all();
        rt.frame(0.016);
        assert!(!element(&rt, "mix-bank").focused);
        assert_eq!(rt.presented_focus_key(), Some(owner));
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn ux11_mounted_null_compact_keyboard_routes_sends_and_inserts() -> anyhow::Result<()> {
    for size in [(1024., 576.), (1440., 900.)] {
        let mut rt = mounted(None)?;
        rt.set_viewport(size, 1.);
        rt.settle_all();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let source = before.tracks()[0].id();
        let next = before.tracks()[1].id();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let master = element(&rt, "mix-strip-master").rect;
        assert!(master[0] + master[2] <= size.0);
        let route = element(&rt, "mix-route-open").rect;
        let hint = element(&rt, "mix-track-hint").rect;
        let insert = element(&rt, "mix-add-insert").rect;
        assert!(route[0] + route[2] + 8. <= hint[0]);
        assert!(hint[0] + hint[2] + 8. <= insert[0]);
        let label = |rt: &Runtime<Studio>, key: &str| element(rt, key).text.unwrap();
        assert!(label(&rt, "mix-track-keys").contains("Shift"));
        assert!(label(&rt, "mix-route-action").ends_with('R'));
        assert!(label(&rt, "mix-insert-action").ends_with('I'));

        rt.update(|_, tx| tx.focus("mix-bank", true));
        rt.frame(0.016);
        press(&mut rt, Key::Home);
        press(&mut rt, Key::Text("r".into()));
        assert!(element(&rt, "mix-route-reverb").focused);
        press(&mut rt, Key::Down);
        assert!(element(&rt, "mix-route-delay").focused);
        press(&mut rt, Key::Escape);
        assert!(element(&rt, "mix-bank").focused);

        // The inline + Send must offer a way forward with no buses yet.
        for _ in 0..3 {
            press(&mut rt, Key::Down);
        }
        let target = send_target_key(source, 0);
        assert!(element(&rt, &target).item_selected);
        press(&mut rt, Key::Enter);
        assert!(element(&rt, "mix-route-reverb").focused);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        rt.frame(0.016);
        rt.repeat_key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert!(element(&rt, "mix-send-search").focused);
        assert!(routing_strip(&rt.state, source).unwrap().sends.is_empty());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        press(&mut rt, Key::Enter);
        let connected = rt.state.song.doc().clone();
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        assert!(element(&rt, &target).item_selected);
        press(&mut rt, Key::Right);
        let gain = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        };
        assert!(element(&rt, &gain.control_key()).item_selected);
        press(&mut rt, Key::Enter);
        assert!(element(&rt, &routing_entry_key(gain)).focused);
        press(&mut rt, Key::Escape);
        press(&mut rt, Key::Left);
        assert!(element(&rt, &target).item_selected);

        let change_track = KeyEvent {
            key: Key::Right,
            mods: rune::Mods::SHIFT,
        };
        rt.key(change_track.clone());
        rt.key_up(change_track);
        rt.frame(0.016);
        assert_eq!(rt.state.track, 1);
        assert!(element(&rt, &format!("mix-select-{next}")).item_selected);
        assert!(label(&rt, "mix-route-channel").contains("02  Soft sub"));
        assert_eq!(label(&rt, "mix-insert-channel"), "Soft sub");
        press(&mut rt, Key::Text("i".into()));
        assert!(element(&rt, "mix-insert-gain_pan").focused);
        assert!(label(&rt, "mix-insert-title").contains("Soft sub"));
        press(&mut rt, Key::End);
        press(&mut rt, Key::Home);
        press(&mut rt, Key::Down);
        assert!(element(&rt, "mix-insert-filter").focused);
        assert!(Arc::ptr_eq(&connected, rt.state.song.doc()));
        press(&mut rt, Key::Enter);
        assert!(element(&rt, "mix-bank").focused);
        assert_eq!(label(&rt, "mix-insert-chain"), "1 FX · Filter");
        assert!(
            rt.state
                .song
                .doc()
                .track(source)
                .unwrap()
                .devices()
                .is_empty()
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 3);
        press(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        assert_eq!(element(&rt, "mix-strip-master").rect, master);
        for _ in 0..3 {
            assert!(rt.state.song.ctl.undo()?);
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

/// These mounted tests intentionally use a lightweight AppSpec without the
/// application's poll callback. Drive the mixer portion explicitly where the
/// behavior under test is poll-owned, matching the production frame loop.
fn mixer_poll_frame(rt: &mut Runtime<Studio>) {
    rt.update(|s, tx| {
        poll(s, tx);
    });
    rt.frame(0.016);
}

#[test]
fn r12_pan_entry_owns_text_before_first_mount_commit() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    rt.update(|s, tx| open_entry(s, Target::Pan(id), "0".into(), tx));
    assert!(rt.state.mix.entry.is_some());
    for key in [Key::Text("2".into()), Key::Text("5".into())] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
    }
    let shifted_r = KeyEvent {
        key: Key::Text("R".into()),
        mods: rune::Mods::SHIFT,
    };
    rt.key(shifted_r.clone());
    rt.key_up(shifted_r);
    rt.frame(0.016);
    let entry = rt.state.mix.entry.as_ref().expect("pan entry");
    assert_eq!(entry.edit.text, "25R");
    assert!(rt.state.mix.popup.is_none());
    assert!(element(&rt, &entry_key(Target::Pan(id))).focused);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert!(rt.state.mix.entry.is_none());
    assert!(element(&rt, "mix-bank").focused);

    rt.update(|s, tx| open_entry(s, Target::Pan(id), "0".into(), tx));
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn r13_send_entry_owns_text_before_first_mount_commit() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(None)?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);

    let target = RoutingTarget::SendLevel {
        track: source,
        index: 0,
    };
    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    assert!(rt.state.mix.routing_entry.is_some());
    for key in [Key::Text("-".into()), Key::Text("3".into())] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
    }
    rt.frame(0.016);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-3");
    assert!(element(&rt, &routing_entry_key(target)).focused);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert!(rt.state.mix.routing_entry.is_none());
    assert_eq!(routing_strip(&rt.state, source).unwrap().sends[0].db, -3.);
    assert!(element(&rt, "mix-bank").focused);

    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.routing_entry.is_none());
    assert!(!rt.state.mix.send_entry.ui.active);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn pan_entry_owns_typed_r_until_focus_returns_to_the_bank() -> anyhow::Result<()> {
    for height in [None, Some(220.)] {
        let mut rt = mounted(height)?;
        let before = rt.state.song.doc().clone();
        let id = before.tracks()[0].id();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        let field = format!("mix-entry-pan-{id}");
        assert!(element(&rt, &field).focused);
        // Pasting the entire value would bypass the single-key routing shortcut.
        for ch in ["2", "5", "R"] {
            press(&mut rt, Key::Text(ch.into()));
        }
        assert!(element(&rt, &field).focused);
        assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25R");
        assert!(rt.find("mix-route-title").is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(element(&rt, "mix-bank").focused);
        press(&mut rt, Key::Text("R".into()));
        assert!(rt.find("mix-route-title").is_some());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn r12_routes_in_default_and_compact_docks_connect_and_undo_without_resize() -> anyhow::Result<()> {
    for height in [300., 220.] {
        let mut rt = mounted(Some(height))?;
        let source = rt.state.song.doc().tracks()[0].id();
        let select = format!("mix-select-{source}");
        rt.click(&select);
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let panel = element(&rt, "mix-panel").rect;
        let bank = element(&rt, "mix-bank").rect;
        let fader = format!("mix-volume-{source}");
        let position = element(&rt, &fader).rect;
        assert!(rt.find(&send_target_key(source, 0)).is_none());
        let [x, y, width, h] = element(&rt, "mix-route-open").rect;
        assert!(x >= panel[0] && y >= panel[1] && y + h <= bank[1] && h >= 24.);
        assert!(x + width <= element(&rt, "mix-point-open").rect[0]);
        let label = |rt: &Runtime<Studio>, key: &str| element(rt, key).text.unwrap();
        assert!(label(&rt, "mix-route-action").contains("Sends & returns"));
        assert!(label(&rt, "mix-route-channel").contains("01  Carbon break"));
        assert!(label(&rt, "mix-route-summary").contains("+ Send"));

        // Route through the real Studio keyboard owners, with separate consent
        // (and separate undo steps) for a new return and the connection.
        press(&mut rt, Key::Text("r".into()));
        assert!(label(&rt, "mix-route-title").contains("Carbon break"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("mix-route-reverb");
        rt.frame(0.016);
        let added = rt.state.song.doc().clone();
        let bus = added.tracks().last().unwrap();
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(routing_strip(&rt.state, source).unwrap().sends.is_empty());
        assert!(element(&rt, "mix-send-search").focused);
        press(&mut rt, Key::Enter);
        assert!(element(&rt, "mix-bank").focused);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends,
            vec![SendSlot {
                target: bus.id(),
                db: -12.,
                pre: false
            }]
        );
        let summary = label(&rt, "mix-route-summary");
        let connected = rt.state.song.doc().clone();
        assert!(
            summary.contains("Post")
                && summary.contains("-12.00 dB")
                && summary.contains(bus.name())
        );
        assert_eq!(element(&rt, "mix-panel").rect, panel);
        assert_eq!(element(&rt, &fader).rect, position);

        // Both strip badges must work as independent targets. The return
        // points back at the real sender, not the arrangement selection.
        for (id, count) in [(bus.id(), "←1"), (source, "→1")] {
            let badge = format!("mix-route-badge-{id}");
            let [bx, by, bw, bh] = element(&rt, &badge).rect;
            let [nx, _, nw, _] = element(&rt, &format!("mix-channel-name-{id}")).rect;
            assert!(nx + nw <= bx && bw >= 24. && bh >= 24.);
            assert!(by + bh <= element(&rt, &format!("mix-mute-{id}")).rect[1]);
            assert_eq!(label(&rt, &format!("mix-route-count-{id}")), count);
            rt.click(&badge);
            rt.frame(0.016);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
            if id == bus.id() {
                assert!(label(&rt, "mix-route-title").contains(bus.name()));
                assert!(label(&rt, "mix-route-feed-0-label").contains("Carbon break"));
                assert!(element(&rt, "mix-route-feed-0").focused);
                press(&mut rt, Key::Enter);
                assert!(element(&rt, "mix-send-search").focused);
                assert!(label(&rt, "mix-send-preview").contains("Carbon break"));
                assert!(Arc::ptr_eq(&connected, rt.state.song.doc()));
                // First Escape cancels the chooser's pending pair only.
                assert!(rt.state.mix.chooser.ui.pending_source.is_some());
                press(&mut rt, Key::Escape);
                assert!(rt.state.mix.chooser.ui.pending_source.is_none());
                assert!(element(&rt, "mix-send-search").focused);
            } else {
                assert!(element(&rt, "mix-route-edit-0").focused);
            }
            press(&mut rt, Key::Escape);
            assert!(rt.state.mix.popup.is_none());
            assert!(element(&rt, "mix-bank").focused);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
            assert!(Arc::ptr_eq(&connected, rt.state.song.doc()));
        }
        rt.click("mix-route-open");
        rt.frame(0.016);
        assert!(label(&rt, "mix-route-slot-0").contains(bus.name()));
        press(&mut rt, Key::Escape);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn r10_pan_axes_preview_and_one_history_in_page_and_dock() -> anyhow::Result<()> {
    for bottom in [None, Some(520.)] {
        for (dx, dy, expected) in [(0., -25., 0.), (25., 40., 0.25), (-25., -40., -0.25)] {
            let mut rt = mounted(bottom)?;
            let before = rt.state.song.doc().clone();
            let id = before.tracks()[0].id();
            assert_eq!(before.tracks()[0].pan(), 0.);
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let rail = format!("mix-pan-{id}");
            let (x, y) = rt.find(&rail).unwrap();
            let idle = element(&rt, &rail);
            rt.pointer_move(x, y);
            rt.frame(0.016);
            let hover = element(&rt, &rail);
            let cursor = rt.cursor();
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(x + dx, y + dy);
            rt.frame(0.016);
            let adjusting = element(&rt, &rail);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(input_control(&rt.state, Target::Pan(id)).value(), expected);
            rt.pointer_up(x + dx, y + dy);
            rt.frame(0.016);
            assert_eq!(rt.state.song.doc().tracks()[0].pan(), expected);
            let history = rt.state.song.ctl.undo_stack();
            if dx == 0. {
                assert_eq!(history.undo_len(), depth);
            } else {
                assert_eq!(history.undo_len(), depth + 1);
                assert_eq!(history.undo_label(), Some("Track Pan"));
                assert!(rt.state.song.ctl.undo()?);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            }
            assert_eq!(cursor, Cursor::ResizeEw);
            assert_ne!(idle.effective_fill, hover.effective_fill);
            assert_ne!(idle.fill, adjusting.fill);
            let cue = element(&rt, &format!("mix-pan-cue-{id}"));
            assert!(cue.text.as_deref().is_some_and(|v| v.contains('↔')));
            assert!(
                cue.rect[1] + cue.rect[3] <= element(&rt, &format!("mix-readout-pan-{id}")).rect[1]
            );
        }
    }
    Ok(())
}

#[test]
fn mixer_fader_uses_physical_travel_and_only_future_shift_deltas() -> anyhow::Result<()> {
    for bottom in [None, Some(520.)] {
        let mut rt = mounted(bottom)?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.state.song.ctl.set_volume(id, -6.)?;
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let [left, top, width, travel] = element(&rt, &format!("mix-volume-{id}")).rect;
        let target = Target::Volume(Some(id));
        let x = left + width * 0.5;
        let y = top + travel * 0.55;
        rt.pointer_down(x, y);
        assert_eq!(input_control(&rt.state, target).value(), -6.);
        rt.pointer_move(x + 35., y + travel * 0.1);
        rt.frame(0.016);
        let coarse = input_control(&rt.state, target).value();
        assert!((coarse + 11.29081).abs() < 0.001);
        rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_move(x, y + travel * 0.1);
        assert_eq!(input_control(&rt.state, target).value(), coarse);
        rt.pointer_move(x, y + travel * 0.15);
        rt.frame(0.016);
        assert!((input_control(&rt.state, target).value() + 11.57774).abs() < 0.001);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
        rt.pointer_up(x, y + travel * 0.175);
        rt.frame(0.016);
        assert!((target.value(&rt.state).unwrap() + 13.04903).abs() < 0.001);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn mixer_pan_fine_motion_returns_to_centre_and_escape_preserves_redo() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    let target = Target::Pan(id);
    let rail = format!("mix-pan-{id}");
    let [left, top, width, height] = element(&rt, &rail).rect;
    let x = left + width - 5.;
    let y = top + height * 0.5;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.pointer_down(x, y);
    assert_eq!(input_control(&rt.state, target).value(), 0.);
    rt.pointer_move(x - 20., y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.pointer_move(x + 10., y + 50.);
    rt.frame(0.016);
    assert_eq!(input_control(&rt.state, target).value(), -0.17);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.pointer_up(x + 27., y);
    rt.frame(0.016);
    assert_eq!(input_control(&rt.state, target).readout(), "C");
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    rt.state.song.ctl.set_pan(id, 0.5)?;
    assert!(rt.state.song.ctl.undo()?);
    let (x, y) = rt.find(&rail).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 18., y);
    rt.frame(0.016);
    assert_eq!(input_control(&rt.state, target).value(), 0.18);
    press(&mut rt, Key::Escape);
    rt.pointer_up(x + 36., y);
    rt.frame(0.016);
    assert!(!input_control(&rt.state, target).active());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(rt.state.song.ctl.redo()?);
    assert_eq!(target.value(&rt.state), Some(0.5));
    Ok(())
}

#[test]
fn mixer_wheel_follows_solo_to_single_column_volume() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    rt.click(&format!("mix-select-{id}"));
    rt.frame(0.016);
    for key in [Key::Down, Key::Down, Key::Right] {
        press(&mut rt, key);
    }
    assert!(element(&rt, &format!("mix-solo-{id}")).item_selected);
    let fader = format!("mix-volume-{id}");
    for _ in 0..16 {
        press(&mut rt, Key::Down);
        if element(&rt, &fader).item_selected {
            break;
        }
    }
    assert!(element(&rt, &fader).item_selected);
    let (x, y) = rt.find(&fader).unwrap();
    rt.pointer_move(x, y);
    rt.wheel_began();
    rt.wheel_event(WheelEvent::new(0., -40.).at(x, y));
    rt.frame(0.016);
    assert!(input_control(&rt.state, Target::Volume(Some(id))).active());
    rt.wheel_ended();
    Ok(())
}

#[test]
fn mixer_wheel_requires_the_active_cell_and_ignores_momentum() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    let before = rt.state.song.doc().clone();
    let id = before.tracks()[0].id();
    let master = Target::Volume(None);
    let initial = master.value(&rt.state).unwrap();
    rt.click("mix-volume-master");
    rt.frame(0.016);
    assert!(element(&rt, "mix-bank").focused);
    assert!(element(&rt, "mix-volume-master").item_selected);
    let (x, y) = rt.find("mix-volume-master").unwrap();
    let (other_x, other_y) = rt.find(&format!("mix-volume-{id}")).unwrap();
    // Rune can retain the scroll owner for a gesture. Give the inactive
    // bank scroll, horizontal swipe and master adjustment separate starts.
    rt.pointer_move(other_x, other_y);
    rt.wheel_began();
    rt.wheel_event(WheelEvent::new(0., -40.).at(other_x, other_y));
    assert!(rt.state.mix.wheel_owner.is_none());
    rt.wheel_ended();
    rt.frame(0.016);
    rt.pointer_move(x, y);
    rt.wheel_began();
    rt.wheel_event(WheelEvent::new(-80., 3.).precise(true).at(x, y));
    let mut momentum = WheelEvent::new(0., -80.).precise(true).at(x, y);
    momentum.momentum = true;
    rt.wheel_event(momentum);
    rt.frame(0.016);
    assert!(rt.state.mix.wheel_owner.is_none());
    assert!(!input_control(&rt.state, Target::Volume(Some(id))).active());
    assert!(!input_control(&rt.state, master).active());
    rt.wheel_ended();
    rt.frame(0.016);
    rt.wheel_began();
    rt.wheel_event(WheelEvent::new(0., -40.).at(x, y));
    rt.frame(0.016);
    assert!(input_control(&rt.state, master).active());
    assert_eq!(input_control(&rt.state, master).value(), initial - 0.5);
    let mut tail = WheelEvent::new(0., -120.).precise(true).at(x, y);
    tail.momentum = true;
    rt.wheel_event(tail);
    assert_eq!(input_control(&rt.state, master).value(), initial - 0.5);
    let mut cancel = WheelEvent::new(0., 0.)
        .phase(rune::GesturePhase::Ended)
        .at(other_x, other_y);
    cancel.cancelled = true;
    rt.wheel_event(cancel);
    rt.frame(0.016);
    assert!(!input_control(&rt.state, master).active());
    assert_eq!(input_control(&rt.state, master).value(), initial);
    rt.pointer_move(x, y);
    rt.wheel_began();
    rt.wheel_event(WheelEvent::new(0., -40.).mods(Mods::SHIFT).at(x, y));
    rt.frame(0.016);
    assert!(input_control(&rt.state, master).active());
    assert_eq!(input_control(&rt.state, master).value(), initial - 0.05);
    rt.update(|_, tx| tx.blur());
    rt.frame(0.016);
    assert!(rt.state.mix.wheel_owner.is_none());
    rt.wheel_ended();
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mixer_ultrawide_grips_and_unity_align_with_the_pinned_output() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    rt.set_viewport((3440., 1440.), 1.);
    rt.settle_all();
    rt.frame(0.016);
    let id = rt.state.song.doc().tracks()[0].id();
    let strip = element(&rt, &format!("mix-strip-{id}")).rect;
    let [left, top, width, travel] = element(&rt, &format!("mix-volume-{id}")).rect;
    let master = element(&rt, "mix-volume-master").rect;
    assert_eq!((top, travel), (master[1], master[3]));
    assert_eq!(strip[2], 264.);
    assert_eq!(width, 74.);
    assert!(element(&rt, &format!("mix-pan-{id}")).rect[2] > 140.);
    let unity = top + 0.15860486 * travel;
    let reference = rt.elements().into_iter().any(|e| {
        let [x, y, w, h] = e.rect;
        e.text.as_deref() == Some("0")
            && x > strip[0]
            && x + w < left + width * 0.5
            && (y + h * 0.5 - unity).abs() <= 1.
    });
    assert!(reference, "missing unity label beside the physical rail");
    rt.state.song.ctl.set_volume(id, -6.)?;
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    let x = left + width * 0.5;
    let y = top + 0.2920542 * travel;
    rt.pointer_down(x, y);
    rt.pointer_up(x, unity);
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc().track(id).unwrap().volume_db().get(), 0.);
    Ok(())
}

#[test]
fn r10_pan_signed_entry_and_knob_reset_leave_offset_alone() -> anyhow::Result<()> {
    use rizzdaw_rune::controller::routing::MixAutomationLane;
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.edit_mix_automation(
        id,
        MixAutomationLane::Pan,
        None,
        Some(rizz_engine::mix::Point {
            tick: 120,
            value: 0.5,
        }),
    )?;
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let readout = format!("mix-readout-pan-{id}");
    let field = format!("mix-entry-pan-{id}");
    rt.click(&readout);
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("+1.1");
    press(&mut rt, Key::Enter);
    assert!(element(&rt, &field).focused);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    press(&mut rt, Key::Command('a'));
    rt.paste("-0.375");
    press(&mut rt, Key::Enter);
    let changed = rt.state.song.doc().clone();
    assert_eq!(changed.track(id).unwrap().pan(), -0.375);
    assert!(element(&rt, "mix-bank").focused);
    let knob = format!("mix-pan-{id}");
    let (x, y) = rt.find(&knob).unwrap();
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    let track = rt.state.song.doc().track(id).unwrap();
    assert_eq!(track.pan(), 0.);
    assert_eq!(v2::Patch::read(track).unwrap().pan[0].value, 0.5);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(element(&rt, &knob).help.unwrap().contains("Double-click"));
    let help = element(&rt, &readout).help.unwrap();
    assert!(help.contains("-0.25") && help.contains("+0.25") && help.contains("0 to reset"));
    Ok(())
}

#[test]
fn w094_pan_ctrl_a_replacement_escape_never_reaches_arrangement() -> anyhow::Result<()> {
    let mut rt = mounted(Some(520.))?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let id = before.tracks()[0].id();
    let field = format!("mix-entry-pan-{id}");
    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("+1.1");
    press(&mut rt, Key::Command('a'));
    assert!(
        rt.state.edit.group.is_empty(),
        "Ctrl+A inside the numeric pan entry must not select arrangement clips"
    );
    rt.paste("-0.375");
    rt.frame(0.016);
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "-0.375");
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    assert!(rt.state.edit.group.is_empty());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn w094_menu_close_preserves_pan_entry_text_and_focus() -> anyhow::Result<()> {
    let mut rt = mounted(Some(520.))?;
    let before = rt.state.song.doc().clone();
    let id = before.tracks()[0].id();
    let field = format!("mix-entry-pan-{id}");
    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("25");
    rt.frame(0.016);

    rt.click("menu-edit");
    rt.frame(0.016);
    assert!(rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25");
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Text("R".into()));
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25R");
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    rt.paste("33");
    rt.click(&format!("mix-mute-{id}"));
    rt.frame(0.016);
    mixer_poll_frame(&mut rt);
    assert!(
        rt.state.mix.entry.is_none(),
        "an ordinary outside click must still cancel the draft after one poll"
    );
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn w094_menu_close_preserves_send_entry_text_and_focus() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(Some(520.))?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let target = RoutingTarget::SendLevel {
        track: source,
        index: 0,
    };
    let field = routing_entry_key(target);
    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("-8");
    rt.frame(0.016);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-8");

    rt.click("menu-edit");
    rt.frame(0.016);
    assert!(rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-8");
    assert!(rt.state.mix.routing_entry.is_some());
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.routing_entry.is_none());
    assert!(!rt.state.mix.send_entry.ui.active);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn w094_floating_send_activation_matrix() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(None)?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);
    rt.update(|s, tx| crate::float::float(s, crate::float::Panel::Mixer, tx));
    rt.frame(0.016);
    let host = rt.state.float_handles[crate::float::Panel::Mixer.key()]
        .key()
        .to_owned();
    rt.with_window(&host, |w| {
        let popup_open = |w: &Runtime<Studio>| {
            matches!(
                w.state.mix.popup,
                Some(RoutingPopup::Send { track, index: 0 }) if track == source
            )
        };
        let escape = |w: &mut Runtime<Studio>| {
            let event = KeyEvent::from(Key::Escape);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        };
        w.window_focus(false);
        w.frame(0.016);
        let target_key = send_target_key(source, 0);
        w.click(&target_key);
        w.frame(0.016);
        assert!(
            popup_open(w),
            "inactive floating mixer first click did not activate the send target"
        );
        escape(w);
        escape(w);
        assert!(!popup_open(w));
        w.window_focus(true);
        w.frame(0.016);
        assert!(w.find(&target_key).is_some());
        w.click(&target_key);
        w.frame(0.016);
        assert!(popup_open(w));
        escape(w);
        escape(w);
        assert!(!popup_open(w));

        w.click(&format!("mix-select-{source}"));
        w.frame(0.016);
        for _ in 0..3 {
            let event = KeyEvent::from(Key::Down);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        }
        assert_eq!(w.state.mix.control_row, MixerControlRow::Send(0));
        let enter = |w: &mut Runtime<Studio>| {
            let event = KeyEvent::from(Key::Enter);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        };
        enter(w);
        assert!(popup_open(w));
        escape(w);
        escape(w);
        assert!(!popup_open(w));

        let target = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        };
        w.click(&target.control_key());
        w.frame(0.016);
        assert_eq!(w.state.mix.control_row, MixerControlRow::Send(0));
        assert_eq!(w.state.mix.control_column, 1);
        enter(w);
        assert!(w.state.mix.routing_entry.is_some());
        assert!(element(w, &routing_entry_key(target)).focused);
    })
    .expect("floating mixer host");
    Ok(())
}

#[test]
fn w094_pointer_bus_selection_owns_keyboard_focus() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(Some(520.))?;
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    rt.frame(0.016);
    rt.click(&format!("mix-select-{bus}"));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
    assert!(element(&rt, &format!("mix-select-{bus}")).item_selected);

    press(&mut rt, Key::Down);
    assert_eq!(rt.state.mix.control_row, MixerControlRow::Pan);
    assert!(element(&rt, &format!("mix-pan-{bus}")).item_selected);
    press(&mut rt, Key::Enter);
    let field = format!("mix-entry-pan-{bus}");
    assert!(element(&rt, &field).focused);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
    Ok(())
}

#[test]
fn r10_pan_compact_keyboard_entry_and_audio_unavailable() -> anyhow::Result<()> {
    for compact in [false, true] {
        let mut rt = mounted(Some(if compact { 220. } else { 520. }))?;
        let id = rt.state.song.doc().tracks()[0].id();
        let knob = format!("mix-pan-{id}");
        let readout = if compact {
            format!("mix-precision-pan-{id}")
        } else {
            format!("mix-readout-pan-{id}")
        };
        assert_eq!(rt.find(&knob).is_none(), compact);
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        press(&mut rt, Key::Down);
        assert!(element(&rt, "mix-bank").focused);
        assert!(element(&rt, if compact { &readout } else { &knob }).item_selected);
        let before = rt.state.song.doc().clone();
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert!(element(&rt, &readout).disabled);
        if !compact {
            assert!(element(&rt, &knob).disabled);
        }
        press(&mut rt, Key::PageUp);
        press(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.update(|s, _| s.lost = false);
        rt.frame(0.016);
        let help = element(&rt, &readout).help.unwrap();
        assert!(help.contains("Page Up") && help.contains("Enter"));
        let up = KeyEvent::from(Key::PageUp);
        rt.key(up.clone());
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.key_up(up);
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.1);
        press(&mut rt, Key::Enter);
        rt.paste("+0.25");
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert!(element(&rt, "mix-bank").focused);
    }
    Ok(())
}
