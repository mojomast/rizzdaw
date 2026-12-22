//! A sound is portable between verified crops. Source identity, crop history,
//! notes and monitor state belong to the session, never the preset file.
use super::{Origin, Studio, Tokens, button, editor, interrupt, texture::Texture};
use crate::design::{CAPTION, LABEL};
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

    fn recall(self, s: &mut Studio, revision: u64, name: &str) {
        if !self.valid() || Self::read(s, revision).is_none() {
            return;
        }
        // Retire even an identical recall. A pending worker can finish, but
        // cannot install its voice or start an import against the new draft.
        interrupt(s);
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

pub(super) struct Picker {
    revision: u64,
    token: Uuid,
    bank: Bank,
    name: TextEdit,
    confirm: Option<usize>,
    message: String,
}

fn open(s: &mut Studio, revision: u64) {
    if s.grain_panel.presets.is_some() || Sound::read(s, revision).is_none() {
        return;
    }
    match Bank::load(&s.paths.local) {
        Ok(bank) => {
            s.grain_panel.presets = Some(Picker {
                revision,
                token: Uuid::new_v4(),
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
    Save,
    Load(usize),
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
    let Some(sound) = Sound::read(s, revision) else {
        return;
    };
    let Some(p) = s.grain_panel.presets.as_mut() else {
        return;
    };
    if p.confirm.is_some() && !matches!(action, Action::Close | Action::Cancel | Action::Delete(_))
    {
        return;
    }
    let result = match action {
        Action::Close => {
            s.grain_panel.presets = None;
            return;
        }
        Action::Load(index) => {
            if let Some((name, preset)) = p.bank.entries().get(index).cloned() {
                preset.recall(s, revision, &name);
            }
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
    let mut head = row().gap(6.).center_y().child(action(
        "grain-presets-back",
        "Back",
        "Return to grain instrument",
        56.,
        Action::Close,
    ));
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
            .size(width - 146., 28.)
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
        let name_w = width - 80. - if show_details { 368. } else { 0. };
        let load = action(
            &format!("grain-preset-load-{i}"),
            name,
            &format!("Recall {name}. {details}"),
            name_w,
            Action::Load(i),
        )
        .help(details.clone())
        .disabled(confirming);
        let mut line = row().gap(6.).center_y().child(load);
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
