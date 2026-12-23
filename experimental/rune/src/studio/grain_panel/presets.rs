//! A sound is portable between verified crops. Source identity, crop history,
//! notes and monitor state belong to the session, never the preset file.
use super::{Origin, Studio, Tokens, button, editor, texture::Texture};
use crate::design::{CAPTION, LABEL};
use rizz_core::{ClipId, MediaId, ProjectId};
use rune::{El, Key, ScrollSpec, TextEdit, col, row, text, text_input};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[path = "presets/bank.rs"]
mod bank;
use bank::Bank;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sound {
    texture: Texture,
    position: f32,
    spray: f32,
}

// Adapted to the pinned voice's historical default window. The five
// physical parameters are the entire contract; no window override.
const FACTORY: [(&str, Sound); 2] = [
    (
        "Vocal",
        Sound {
            texture: Texture {
                size_ms: 110.,
                density: 18.,
                pitch: 0.,
            },
            position: 0.45,
            spray: 0.12,
        },
    ),
    (
        "Scatter",
        Sound {
            texture: Texture {
                size_ms: 28.,
                density: 32.,
                pitch: 0.,
            },
            position: 0.02,
            spray: 0.18,
        },
    ),
];

impl Sound {
    fn valid(self) -> bool {
        self.texture.valid()
            && (0.0..=1.).contains(&self.position)
            && (0.0..=1.).contains(&self.spray)
    }

    fn read(s: &Studio, revision: u64) -> Option<Self> {
        let state = &s.grain_panel;
        if !editor::current(s, revision)
            || state.entry.is_some()
            || state.texture_edit.is_some()
            || state.ui.drag.is_some()
        {
            return None;
        }
        let capture = state.capture.as_ref()?;
        let Origin::Clip { texture, .. } = &capture.origin else {
            return None;
        };
        Some(Self {
            texture: *texture,
            position: capture.preview.position,
            spray: capture.preview.spray,
        })
    }

    fn describe(self) -> String {
        format!(
            "{} ms · {}/s · {:+} st · Position {:.2}% · Spray {:.2}%",
            self.texture.size_ms,
            self.texture.density,
            self.texture.pitch,
            self.position * 100.,
            self.spray * 100.
        )
    }

    fn apply_preview(self, s: &mut Studio) {
        super::instrument::interrupt(s);
        if let Some(capture) = &mut s.grain_panel.capture
            && let Origin::Clip { texture, .. } = &mut capture.origin
        {
            *texture = self.texture;
            capture.preview.position = self.position;
            capture.preview.spray = self.spray;
        }
    }

    fn recall(self, s: &mut Studio, revision: u64, name: &str) {
        if !self.valid() || Self::read(s, revision).is_none() {
            return;
        }
        // Retire even an identical recall. A pending worker can finish, but
        // cannot install its voice or start an import against the new draft.
        super::interrupt(s);
        if let Some(capture) = &mut s.grain_panel.capture
            && let Origin::Clip { texture, .. } = &mut capture.origin
        {
            *texture = self.texture;
            capture.preview.position = self.position;
            capture.preview.spray = self.spray;
            s.notice = format!("Grain · {name} · prepare keys to play");
        }
    }
}

fn factory_entries() -> [(&'static str, Sound); 3] {
    [
        FACTORY[0],
        FACTORY[1],
        (
            "Init",
            Sound {
                texture: Texture::default(),
                position: 0.5,
                spray: 0.,
            },
        ),
    ]
}

pub(super) struct Picker {
    revision: u64,
    token: Uuid,
    session: ProjectId,
    media: MediaId,
    selected: Option<ClipId>,
    initial: Sound,
    comparing: Option<(String, Sound)>,
    bank: Bank,
    name: TextEdit,
    confirm: Option<usize>,
    message: String,
}

/// Workspace hide / focus loss during Compare is cancellation, never implicit Keep.
/// Restores `initial` only into the exact capture owned when the picker opened.
pub(super) fn interrupt(s: &mut Studio) {
    let Some(picker) = s.grain_panel.presets.take() else {
        return;
    };
    if picker.comparing.is_none() || s.grain_panel.revision != picker.revision {
        return;
    }
    let selected = s.selected().map(|c| c.id());
    if selected != picker.selected {
        return;
    }
    let is_current = s
        .grain_panel
        .capture
        .as_ref()
        .is_some_and(|c| c.current(s) && c.preview.data_revision == picker.revision);
    if !is_current {
        return;
    }
    if let Some(capture) = s.grain_panel.capture.as_mut()
        && let Origin::Clip {
            selection, texture, ..
        } = &mut capture.origin
        && selection.session == picker.session
        && selection.media == picker.media
    {
        *texture = picker.initial.texture;
        capture.preview.position = picker.initial.position;
        capture.preview.spray = picker.initial.spray;
    }
}

fn open(s: &mut Studio, revision: u64) {
    let Some(initial) = Sound::read(s, revision) else {
        return;
    };
    if s.grain_panel.presets.is_some() {
        return;
    }
    let Some((session, media)) = s
        .grain_panel
        .capture
        .as_ref()
        .and_then(|c| match &c.origin {
            Origin::Clip { selection, .. } => Some((selection.session, selection.media)),
            Origin::Reference { .. } => None,
        })
    else {
        return;
    };
    let selected = s.selected().map(|c| c.id());
    match Bank::load(&s.paths.local) {
        Ok(bank) => {
            s.grain_panel.presets = Some(Picker {
                revision,
                token: Uuid::new_v4(),
                session,
                media,
                selected,
                initial,
                comparing: None,
                bank,
                name: TextEdit::default(),
                confirm: None,
                message: "Local presets save size, density, pitch, position and spray. Source, crop and phrase stay out of the preset.".into(),
            })
        }
        Err(error) => s.notice = format!("Cannot open grain presets: {error}"),
    }
}

pub(super) fn bar(s: &Studio, t: Tokens, revision: u64) -> El {
    let current = Sound::read(s, revision);
    let mut bar = row().key("grain-preset-bar").gap(4.);
    let init = Sound {
        texture: Texture::default(),
        position: 0.5,
        spray: 0.,
    };
    for ((name, sound), (key, width)) in FACTORY.into_iter().chain([("Init", init)]).zip([
        ("grain-preset-vocal", 56.),
        ("grain-preset-scatter", 68.),
        ("grain-preset-init", 48.),
    ]) {
        let face = button(
            t,
            key,
            name,
            &format!("Recall {name} grain texture"),
            width,
            move |s| {
                if s.grain_panel.presets.is_none() {
                    sound.recall(s, revision, name);
                }
            },
        )
        .help(format!("{} · keeps crop and phrase", sound.describe()))
        .press_on_return()
        .disabled(current.is_none());
        bar = bar.child(if current == Some(sound) {
            face.fill(t.accent.alpha(0.24))
        } else {
            face
        });
    }
    bar.child(
        button(
            t,
            "grain-presets",
            "Save/load…",
            "Save or recall a grain texture",
            92.,
            move |s| open(s, revision),
        )
        .help("Save or recall five grain controls on this computer. The project stores printed audio, not a live grain instrument.")
        .press_on_return()
        .disabled(current.is_none()),
    )
}

#[derive(Clone, Copy)]
enum Action {
    Close,
    Revert,
    Save,
    Load(usize),
    CompareSaved(usize),
    CompareFactory(usize),
    Arm(usize),
    Delete(usize),
    Cancel,
}

fn act(s: &mut Studio, token: Uuid, action: Action) {
    let Some(p) = &s.grain_panel.presets else {
        return;
    };
    if p.token != token {
        return;
    }
    let revision = p.revision;
    let initial = p.initial;
    let comparing = p.comparing.is_some();
    let Some(sound) = Sound::read(s, revision) else {
        return;
    };
    let Some(p) = s.grain_panel.presets.as_mut() else {
        return;
    };
    if p.confirm.is_some()
        && !matches!(
            action,
            Action::Close | Action::Revert | Action::Cancel | Action::Delete(_)
        )
    {
        return;
    }
    let result = match action {
        Action::Close => {
            // Explicit Keep/Back: clear picker before interrupt so compared controls stay kept.
            s.grain_panel.presets = None;
            if comparing {
                super::interrupt(s);
            }
            return;
        }
        Action::Revert => {
            initial.recall(s, revision, "Cancelled");
            return;
        }
        Action::Load(index) => {
            if let Some((name, preset)) = p.bank.entries().get(index).cloned() {
                preset.recall(s, revision, &name);
            }
            return;
        }
        Action::CompareSaved(index) => {
            let Some((name, preset)) = p.bank.entries().get(index).cloned() else {
                return;
            };
            if !preset.valid() {
                return;
            }
            p.comparing = Some((name.clone(), preset));
            p.message = format!(
                "Comparing {name}: {} · original: {}",
                preset.describe(),
                initial.describe()
            );
            preset.apply_preview(s);
            return;
        }
        Action::CompareFactory(index) => {
            let entries = factory_entries();
            let Some(&(name, preset)) = entries.get(index) else {
                return;
            };
            if !preset.valid() {
                return;
            }
            p.comparing = Some((name.to_owned(), preset));
            p.message = format!(
                "Comparing {name}: {} · original: {}",
                preset.describe(),
                initial.describe()
            );
            preset.apply_preview(s);
            return;
        }
        Action::Save => p.bank.add(&s.paths.local, &p.name.text, sound).map(|_| {
            p.message = format!("Saved {} on this computer", p.name.text.trim());
            p.name = TextEdit::default();
        }),
        Action::Arm(index) => {
            let Some((name, _)) = p.bank.entries().get(index) else {
                return;
            };
            p.confirm = Some(index);
            p.token = Uuid::new_v4();
            p.message = format!("Delete “{name}” from this computer?");
            return;
        }
        Action::Delete(index) if p.confirm == Some(index) => {
            p.bank.remove(&s.paths.local, index).map(|_| {
                p.message = "Preset deleted".into();
            })
        }
        Action::Delete(_) => return,
        Action::Cancel => {
            p.message.clear();
            Ok(())
        }
    };
    p.confirm = None;
    p.token = Uuid::new_v4();
    if let Err(error) = result {
        p.message = error.to_string();
    }
}

pub(super) fn view(p: &Picker, t: Tokens, w: f32, h: f32) -> El {
    let token = p.token;
    let width = (w - 24.).max(256.);
    let action = |key: &str, face: &str, label: &str, size, event| {
        button(t, key, face, label, size, move |s| act(s, token, event)).press_on_return()
    };
    let comparing = p.comparing.is_some();
    let mut head = row().gap(6.).center_y().child(action(
        "grain-presets-back",
        if comparing { "Keep" } else { "Back" },
        if comparing {
            "Keep compared preset and return to grain instrument"
        } else {
            "Return to grain instrument"
        },
        56.,
        Action::Close,
    ));
    if comparing && p.confirm.is_none() {
        head = head.child(action(
            "grain-presets-revert",
            "Cancel",
            "Restore original five grain controls and close",
            68.,
            Action::Revert,
        ));
    }
    if let Some(index) = p.confirm {
        head = head
            .child(action(
                "grain-presets-cancel",
                "Cancel",
                "Keep preset",
                72.,
                Action::Cancel,
            ))
            .child(action(
                "grain-presets-confirm",
                "Delete",
                "Confirm preset deletion",
                76.,
                Action::Delete(index),
            ));
    } else {
        let name = text_input(&p.name, LABEL)
            .key("grain-preset-name")
            .label("New grain preset name")
            .placeholder("Name this texture", t.secondary)
            .single_line()
            .max_len(32)
            .size((width - if comparing { 220. } else { 146. }).max(96.), 28.)
            .padding(4.)
            .fill(t.background)
            .color(t.text)
            .border(1., t.stroke)
            .on_mount(|_: &mut Studio, tx| tx.focus("grain-preset-name", false))
            .on_edit_opt(move |s: &mut Studio| {
                s.grain_panel
                    .presets
                    .as_mut()
                    .filter(|p| p.token == token)
                    .map(|p| &mut p.name)
            })
            .on_submit(move |s: &mut Studio, tx| {
                act(s, token, Action::Save);
                tx.instant();
            });
        head = head.child(name).child(action(
            "grain-preset-save",
            "Save as",
            "Save current texture on this computer",
            78.,
            Action::Save,
        ));
    }
    let confirming = p.confirm.is_some();
    let body = col()
        .key("grain-preset-library")
        .size(w, h)
        .padding(12.)
        .gap(6.)
        .fill(t.panel)
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.key != Key::Escape {
                return false;
            }
            act(
                s,
                token,
                if confirming {
                    Action::Cancel
                } else if comparing {
                    Action::Revert
                } else {
                    Action::Close
                },
            );
            if !confirming {
                tx.focus_when_shown("grain-presets", true);
            }
            tx.instant();
            true
        })
        .child(head)
        .child(
            text(p.message.clone())
                .key("grain-preset-status")
                .font(CAPTION)
                .color(if confirming { t.danger } else { t.secondary })
                .w(width)
                .wrap(),
        );
    let mut factory_row = row()
        .gap(4.)
        .center_y()
        .child(text("Factory").font(CAPTION).color(t.secondary).w(54.));
    for (i, (name, sound)) in factory_entries().into_iter().enumerate() {
        let active = p
            .comparing
            .as_ref()
            .is_some_and(|(n, s)| n == name && *s == sound);
        let btn = action(
            &format!("grain-preset-compare-factory-{i}"),
            name,
            &format!("Compare factory {name}: {}", sound.describe()),
            64.,
            Action::CompareFactory(i),
        )
        .disabled(confirming);
        factory_row = factory_row.child(if active {
            btn.fill(t.accent.alpha(0.24))
        } else {
            btn
        });
    }
    let body = body.child(factory_row);
    if p.bank.entries().is_empty() {
        return body.child(text("No saved textures yet").font(LABEL).color(t.text));
    }
    // Keep the save/confirmation buttons in reach even from the final row.
    let mut list = col()
        .gap(6.)
        .w(width)
        .grow(1.)
        .scroll(ScrollSpec::default());
    for (i, (name, sound)) in p.bank.entries().iter().enumerate() {
        let details = sound.describe();
        let show_details = width >= 640.;
        let name_w = (width - 156. - if show_details { 368. } else { 0. }).max(72.);
        let active = p
            .comparing
            .as_ref()
            .is_some_and(|(n, s)| n == name && *s == *sound);
        let load = action(
            &format!("grain-preset-load-{i}"),
            name,
            &format!("Recall {name}. {details}"),
            name_w,
            Action::Load(i),
        )
        .help(details.clone())
        .disabled(confirming);
        let compare = action(
            &format!("grain-preset-compare-{i}"),
            "Compare",
            &format!("Compare {name} without closing. {details}"),
            70.,
            Action::CompareSaved(i),
        )
        .disabled(confirming);
        let compare = if active {
            compare.fill(t.accent.alpha(0.24))
        } else {
            compare
        };
        let mut line = row().gap(6.).center_y().child(load).child(compare);
        if show_details {
            line = line.child(
                text(details)
                    .w(362.)
                    .font(CAPTION)
                    .color(t.secondary)
                    .truncate(),
            );
        }
        list = list.child(
            line.child(
                action(
                    &format!("grain-preset-delete-{i}"),
                    "Delete",
                    &format!("Delete {name}"),
                    68.,
                    Action::Arm(i),
                )
                .disabled(confirming),
            ),
        );
    }
    body.child(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{self, Panel};
    use rune::{Cx, Env, KeyEvent, Runtime};
    use std::{
        path::Path,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn current_five(s: &Studio) -> [f32; 5] {
        let capture = s.grain_panel.capture.as_ref().unwrap();
        let Origin::Clip { texture, .. } = &capture.origin else {
            panic!("expected clip origin");
        };
        [
            texture.size_ms,
            texture.density,
            texture.pitch,
            capture.preview.position,
            capture.preview.spray,
        ]
    }

    fn current_crop(s: &Studio) -> super::super::frames::Span {
        let capture = s.grain_panel.capture.as_ref().unwrap();
        let Origin::Clip { crop, .. } = &capture.origin else {
            panic!("expected clip origin");
        };
        crop.current
    }

    #[test]
    fn compare_saved_and_factory_presets_cancel_cleanly_preserve_crop_phrase_retire_keys_persist_and_refuse_stale()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let local = dir.path().join("local");
        std::fs::create_dir_all(&local)?;
        let path = crate::Controller::create(&dir.path().join("Presets.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let track = song.ctl.add_track("Grain Source")?;
        let clip_a = song.ctl.import_audio(&audio, track, 0)?;
        let clip_b = song.ctl.duplicate_clip(clip_a)?;
        song.ctl.move_clip(clip_b, 3840)?;
        let saved_path = dir.path().join("PresetsSaved.rizz");
        song.ctl.save_as(&saved_path)?;
        song.reindex();

        let ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        let before = song.doc().clone();

        let setup_studio = |song: crate::Score| {
            let mut s = Studio::new(song);
            s.paths.local = local.clone();
            s.switch(crate::Page::Arrange);
            s.layout = Default::default();
            s.select_clip(ti, 0);
            workspace::open(&mut s);
            workspace::activate_editor(&mut s, Panel::Grains);
            super::super::request_clip(&mut s);
            let until = Instant::now() + Duration::from_secs(15);
            while s.grain_panel.loader.waiting() {
                super::super::project::poll(&mut s);
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            s
        };

        let mut s = setup_studio(song);
        // Set a custom 5-control sound, custom crop, and custom phrase.
        let initial_sound = Sound {
            texture: Texture {
                size_ms: 95.,
                density: 14.,
                pitch: 3.5,
            },
            position: 0.31,
            spray: 0.07,
        };
        let rev0 = s.grain_panel.revision;
        initial_sound.recall(&mut s, rev0, "Custom");
        s.grain_panel.instrument.test_phrase_mut().text = "c4:8 d4:8 e4:4".into();
        if let Some(c) = &mut s.grain_panel.capture
            && let Origin::Clip { crop, .. } = &mut c.origin
        {
            let next = super::super::frames::Span {
                start: crop.bounds.start + 32,
                end: crop.bounds.end - 32,
            };
            assert!(crop.set(next));
            (c.preview.crop_start, c.preview.crop_end) = crop.current.normalized(crop.bounds);
        }
        let saved_crop = current_crop(&s);
        let saved_five = [95., 14., 3.5, 0.31, 0.07];
        assert_eq!(current_five(&s), saved_five);

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 460.),
            (760., 460.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        // 1. Save a custom preset to local bank, then close picker.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.update(|s, tx| {
            s.grain_panel.presets.as_mut().unwrap().name.text = "Warm Pad".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.click("grain-preset-save");
        rt.frame(0.016);
        assert!(rt.find("grain-preset-load-0").is_some());
        rt.click("grain-presets-back");
        rt.frame(0.016);

        // 2. Change to a distinct starting sound, prepare keys and hold a key gate!
        let working = Sound {
            texture: Texture {
                size_ms: 60.,
                density: 24.,
                pitch: -4.0,
            },
            position: 0.62,
            spray: 0.22,
        };
        let rev1 = rt.state.grain_panel.revision;
        working.recall(&mut rt.state, rev1, "Working");
        let working_five = [60., 24., -4.0, 0.62, 0.22];
        assert_eq!(current_five(&rt.state), working_five);

        rt.click("grain-prepare");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rt.state.grain_panel.instrument.test_ready() {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.016);
        rt.click("grain-note-60");
        rt.frame(0.016);
        assert!(rt.state.grain_panel.instrument.test_gate());

        // 3. Open picker, compare factory Vocal, compare saved "Warm Pad", verify held-key retirement,
        //    5-control recall, and crop/phrase preservation.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-factory-0");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), [110., 18., 0., 0.45, 0.12]);
        assert!(!rt.state.grain_panel.instrument.test_gate());
        assert!(!rt.state.grain_panel.instrument.test_ready());
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(
            rt.state.grain_panel.instrument.test_phrase(),
            "c4:8 d4:8 e4:4"
        );
        assert!(rt.find("grain-presets-revert").is_some());

        rt.click("grain-preset-compare-0");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), saved_five);
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(
            rt.state.grain_panel.instrument.test_phrase(),
            "c4:8 d4:8 e4:4"
        );

        // 4. Clean cancel via Escape restores exact `working_five` and closes picker.
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), working_five);
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(
            rt.state.grain_panel.instrument.test_phrase(),
            "c4:8 d4:8 e4:4"
        );

        // 5. Re-open, compare factory Scatter, and cleanly cancel via Cancel button (`grain-presets-revert`).
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-factory-1");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), [28., 32., 0., 0.02, 0.18]);
        rt.click("grain-presets-revert");
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), working_five);

        // 6. Stale-selection refusal: capture token + revision, swap clip selection, verify stale act/recall no-ops.
        rt.click("grain-presets");
        rt.frame(0.016);
        let stale_token = rt.state.grain_panel.presets.as_ref().unwrap().token;
        let stale_rev = rt.state.grain_panel.revision;
        rt.update(|s, tx| {
            s.select_clip(ti, 1);
            tx.instant();
        });
        act(&mut rt.state, stale_token, Action::CompareSaved(0));
        initial_sound.recall(&mut rt.state, stale_rev, "Stale");
        assert_eq!(current_five(&rt.state), working_five);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

        // 7. Restart persistence: fresh Studio instance loads "Warm Pad" from `local` and recalls all 5 controls.
        let reloaded_song = crate::Score::load(&saved_path, true)?;
        let mut s2 = setup_studio(reloaded_song);
        let rev2 = s2.grain_panel.revision;
        open(&mut s2, rev2);
        let tok2 = s2.grain_panel.presets.as_ref().unwrap().token;
        assert_eq!(
            s2.grain_panel
                .presets
                .as_ref()
                .unwrap()
                .bank
                .entries()
                .len(),
            1
        );
        act(&mut s2, tok2, Action::Load(0));
        assert_eq!(current_five(&s2), saved_five);
        Ok(())
    }

    #[test]
    fn compare_interruption_cancels_on_focus_loss_or_hide_restores_only_owned_capture_and_covers_keep_escape_delete_and_stale()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let local = dir.path().join("local");
        std::fs::create_dir_all(&local)?;
        let path = crate::Controller::create(&dir.path().join("PresetsInterrupt.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let track = song.ctl.add_track("Grain Source")?;
        let clip_a = song.ctl.import_audio(&audio, track, 0)?;
        let clip_b = song.ctl.duplicate_clip(clip_a)?;
        song.ctl.move_clip(clip_b, 3840)?;
        song.reindex();

        let ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        let before = song.doc().clone();

        let mut s = Studio::new(song);
        s.paths.local = local.clone();
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        s.select_clip(ti, 0);
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);
        super::super::request_clip(&mut s);
        let until = Instant::now() + Duration::from_secs(15);
        while s.grain_panel.loader.waiting() {
            super::super::project::poll(&mut s);
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }

        // Playable numeric MIDI phrase, custom crop, and custom saved preset.
        let phrase = "60:96 64:84 67:96";
        s.grain_panel.instrument.test_phrase_mut().text = phrase.into();
        if let Some(c) = &mut s.grain_panel.capture
            && let Origin::Clip { crop, .. } = &mut c.origin
        {
            let next = super::super::frames::Span {
                start: crop.bounds.start + 64,
                end: crop.bounds.end - 64,
            };
            assert!(crop.set(next));
            (c.preview.crop_start, c.preview.crop_end) = crop.current.normalized(crop.bounds);
        }
        let saved_crop = current_crop(&s);
        let saved_preset = Sound {
            texture: Texture {
                size_ms: 88.,
                density: 16.,
                pitch: 5.0,
            },
            position: 0.27,
            spray: 0.09,
        };
        let saved_five = [88., 16., 5.0, 0.27, 0.09];
        let rev0 = s.grain_panel.revision;
        saved_preset.recall(&mut s, rev0, "Saved");

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 460.),
            (760., 460.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        // Save "Amber" into local bank.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.update(|s, tx| {
            s.grain_panel.presets.as_mut().unwrap().name.text = "Amber".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.click("grain-preset-save");
        rt.frame(0.016);
        rt.click("grain-presets-back");
        rt.frame(0.016);

        let starting = Sound {
            texture: Texture {
                size_ms: 54.,
                density: 22.,
                pitch: -3.0,
            },
            position: 0.61,
            spray: 0.19,
        };
        let starting_five = [54., 22., -3.0, 0.61, 0.19];
        let rev1 = rt.state.grain_panel.revision;
        starting.recall(&mut rt.state, rev1, "Starting");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), starting_five);

        // 1. Compare -> workspace interrupt (focus loss / hide) is cancellation, NOT implicit Keep.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-factory-0"); // Vocal
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), [110., 18., 0., 0.45, 0.12]);
        rt.update(|s, tx| {
            workspace::interrupt(s);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(
            current_five(&rt.state),
            starting_five,
            "workspace interrupt during Compare must restore starting sound, not implicitly Keep"
        );
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(rt.state.grain_panel.instrument.test_phrase(), phrase);
        assert_eq!(Bank::load(&local)?.entries().len(), 1);

        // Also test hide/tab switch while comparing saved "Amber".
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-0");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), saved_five);
        rt.update(|s, tx| {
            workspace::activate_editor(s, Panel::Notes);
            workspace::activate_editor(s, Panel::Grains);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), starting_five);
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(rt.state.grain_panel.instrument.test_phrase(), phrase);

        // 2. Explicit Keep (`grain-presets-back` while comparing) keeps compared sound.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-0");
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), saved_five);
        rt.click("grain-presets-back"); // Keep
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), saved_five);
        assert_eq!(current_crop(&rt.state), saved_crop);
        assert_eq!(rt.state.grain_panel.instrument.test_phrase(), phrase);

        // Restore starting sound for remaining checks.
        let rev2 = rt.state.grain_panel.revision;
        starting.recall(&mut rt.state, rev2, "Starting");
        rt.frame(0.016);

        // 3. Escape while comparing restores starting sound.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-factory-1"); // Scatter
        rt.frame(0.016);
        assert_eq!(current_five(&rt.state), [28., 32., 0., 0.02, 0.18]);
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc.clone());
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), starting_five);

        // 4. Delete-confirm cancellation (both Escape and Cancel button) preserves bank.
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-0");
        rt.frame(0.016);
        rt.click("grain-preset-delete-0");
        rt.frame(0.016);
        assert!(rt.find("grain-presets-confirm").is_some());
        rt.key(esc.clone());
        rt.key_up(esc.clone());
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_some());
        assert!(rt.find("grain-presets-confirm").is_none());
        assert_eq!(Bank::load(&local)?.entries().len(), 1);
        rt.click("grain-preset-delete-0");
        rt.frame(0.016);
        rt.click("grain-presets-cancel");
        rt.frame(0.016);
        assert!(rt.find("grain-presets-confirm").is_none());
        assert_eq!(Bank::load(&local)?.entries().len(), 1);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.frame(0.016);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(current_five(&rt.state), starting_five);

        // 5. Stale selection & replacement capture: interrupt restores ONLY the owned capture,
        //    never a replacement capture (even when sharing the same MediaId!).
        rt.click("grain-presets");
        rt.frame(0.016);
        rt.click("grain-preset-compare-factory-0"); // Vocal on clip_a
        rt.frame(0.016);
        let stale_token = rt.state.grain_panel.presets.as_ref().unwrap().token;
        // Load clip_b in a helper Studio to obtain a genuine replacement Capture with distinct controls.
        let mut s_b = Studio::new(crate::Score::load(&path, true)?);
        let track_b = s_b.song.ctl.add_track("Replacement")?;
        s_b.song.ctl.import_audio(&audio, track_b, 0)?;
        s_b.song.reindex();
        let ti_b = s_b
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track_b)
            .unwrap();
        s_b.select_clip(ti_b, 0);
        workspace::open(&mut s_b);
        workspace::activate_editor(&mut s_b, Panel::Grains);
        super::super::request_clip(&mut s_b);
        let until = Instant::now() + Duration::from_secs(15);
        while s_b.grain_panel.loader.waiting() {
            super::super::project::poll(&mut s_b);
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        let replacement_sound = Sound {
            texture: Texture {
                size_ms: 145.,
                density: 9.,
                pitch: 7.0,
            },
            position: 0.81,
            spray: 0.04,
        };
        let replacement_five = [145., 9., 7.0, 0.81, 0.04];
        let rev_b = s_b.grain_panel.revision;
        replacement_sound.recall(&mut s_b, rev_b, "Replacement");
        let replacement_capture = s_b.grain_panel.capture.take().unwrap();

        // Swap selection to clip_b (stale selection) and install the replacement capture while
        // clip_a's Picker is still open; stale act must no-op and interrupt must NOT overwrite it.
        rt.state.select_clip(ti, 1);
        act(&mut rt.state, stale_token, Action::CompareSaved(0));
        rt.state.grain_panel.capture = Some(replacement_capture);
        workspace::interrupt(&mut rt.state);
        assert!(rt.state.grain_panel.presets.is_none());
        assert_eq!(
            current_five(&rt.state),
            replacement_five,
            "interrupt must never restore clip_a's initial sound into a replacement capture"
        );
        assert_eq!(rt.state.grain_panel.instrument.test_phrase(), phrase);
        assert_eq!(Bank::load(&local)?.entries().len(), 1);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
